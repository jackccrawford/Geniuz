//! Takes the header fields with unknown codes out of a received message.
//!
//! The D-Bus specification asks for such fields to be ignored. They're taken out before anything
//! decodes the header, because decoding a value can fail for reasons that have nothing to do with
//! its bytes, such as a file descriptor that wasn't sent, and an error ends the connection.

use zvariant::{Endian, Signature};

use crate::message::header::MIN_MESSAGE_SIZE;

/// The last field code that the specification defines, `UNIX_FDS`. Code 0 is invalid rather than
/// unknown, so it's left in, for the decoding of the header to refuse.
const LAST_CODE: u8 = 9;

/// How many variants a value can be in, at most.
const MAX_DEPTH: u8 = 64;

/// `msg`, a whole message whose fields end at `header_len`, without its unknown fields, and where
/// its fields end now.
///
/// `None` if the fields can't be followed to their end: then the header is malformed.
pub(crate) fn remove(msg: Vec<u8>, header_len: usize, endian: Endian) -> Option<(Vec<u8>, usize)> {
    let header = msg.get(..header_len)?;
    let mut known = vec![];
    let mut found_unknown = false;
    let mut pos = MIN_MESSAGE_SIZE;
    while pos < header_len {
        let start = align(pos, 8)?;
        let code = *header.get(start)?;
        let end = skip_variant(header, start + 1, endian, 0)?;
        if code > LAST_CODE {
            found_unknown = true;
        } else {
            known.push(start..end);
        }
        pos = end;
    }
    if !found_unknown {
        return Some((msg, header_len));
    }

    let body = msg.get(align(header_len, 8)?..)?;
    let mut out = Vec::with_capacity(msg.len());
    out.extend_from_slice(&msg[..MIN_MESSAGE_SIZE]);
    for field in known {
        // Each field starts at a multiple of 8, so the alignment inside it stays right.
        out.resize(align(out.len(), 8)?, 0);
        out.extend_from_slice(&msg[field]);
    }
    let header_len = out.len();
    let fields_len = u32::try_from(header_len - MIN_MESSAGE_SIZE).ok()?;
    out[MIN_MESSAGE_SIZE - 4..MIN_MESSAGE_SIZE].copy_from_slice(&match endian {
        Endian::Little => fields_len.to_le_bytes(),
        Endian::Big => fields_len.to_be_bytes(),
    });
    out.resize(align(header_len, 8)?, 0);
    out.extend_from_slice(body);

    Some((out, header_len))
}

fn align(pos: usize, to: usize) -> Option<usize> {
    pos.checked_next_multiple_of(to)
}

/// The position `len` after `pos`, if `bytes` go that far.
fn step(bytes: &[u8], pos: usize, len: usize) -> Option<usize> {
    pos.checked_add(len).filter(|end| *end <= bytes.len())
}

/// The length at `pos`, and the position after it.
fn read_len(bytes: &[u8], pos: usize, endian: Endian) -> Option<(usize, usize)> {
    let start = align(pos, 4)?;
    let end = step(bytes, start, 4)?;
    let len = bytes[start..end].try_into().ok()?;
    let len = match endian {
        Endian::Little => u32::from_le_bytes(len),
        Endian::Big => u32::from_be_bytes(len),
    };

    Some((usize::try_from(len).ok()?, end))
}

/// Where the variant at `pos` ends.
fn skip_variant(bytes: &[u8], pos: usize, endian: Endian, depth: u8) -> Option<usize> {
    if depth == MAX_DEPTH {
        return None;
    }
    let start = step(bytes, pos, 1)?;
    let end = step(bytes, start, usize::from(bytes[pos]))?;
    let text = std::str::from_utf8(&bytes[start..end]).ok()?;
    let signature = Signature::try_from(text).ok()?;
    // A variant holds exactly one value: `yy`, say, is read as `(yy)`, which it isn't.
    if signature == Signature::Unit || signature.to_string() != text {
        return None;
    }

    skip_value(&signature, bytes, step(bytes, end, 1)?, endian, depth)
}

/// Where the value of type `signature` at `pos` ends.
fn skip_value(
    signature: &Signature,
    bytes: &[u8],
    pos: usize,
    endian: Endian,
    depth: u8,
) -> Option<usize> {
    let fixed = |size| step(bytes, align(pos, size)?, size);
    match signature {
        Signature::U8 => fixed(1),
        Signature::I16 | Signature::U16 => fixed(2),
        Signature::Bool | Signature::I32 | Signature::U32 => fixed(4),
        #[cfg(unix)]
        Signature::Fd => fixed(4),
        Signature::I64 | Signature::U64 | Signature::F64 => fixed(8),
        Signature::Str | Signature::ObjectPath => {
            let (len, start) = read_len(bytes, pos, endian)?;
            // The 0 byte at the end isn't counted.
            step(bytes, start, len.checked_add(1)?)
        }
        Signature::Signature => {
            let len = usize::from(*bytes.get(pos)?);
            step(bytes, pos, len + 2)
        }
        Signature::Variant => skip_variant(bytes, pos, endian, depth + 1),
        Signature::Array(child) => {
            let (len, start) = read_len(bytes, pos, endian)?;
            // The padding before the first element isn't counted, and is there without one too.
            step(bytes, align(start, alignment(child.signature()))?, len)
        }
        Signature::Dict { .. } => {
            let (len, start) = read_len(bytes, pos, endian)?;
            step(bytes, align(start, 8)?, len)
        }
        Signature::Structure(fields) => fields.iter().try_fold(align(pos, 8)?, |pos, field| {
            skip_value(field, bytes, pos, endian, depth)
        }),
        // Not in the D-Bus format.
        _ => None,
    }
}

fn alignment(signature: &Signature) -> usize {
    match signature {
        Signature::U8 | Signature::Signature | Signature::Variant => 1,
        Signature::I16 | Signature::U16 => 2,
        Signature::I64
        | Signature::U64
        | Signature::F64
        | Signature::Dict { .. }
        | Signature::Structure(_) => 8,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use zvariant::{ObjectPath, Value, serialized::Context, to_bytes};

    const ENDIANS: [Endian; 2] = [Endian::Little, Endian::Big];

    fn values() -> Vec<Value<'static>> {
        let map: HashMap<String, Value<'static>> = [
            ("a".into(), Value::from(1u8)),
            ("bcd".into(), Value::from(2.5f64)),
        ]
        .into();
        vec![
            Value::from(7u8),
            Value::from(true),
            Value::from(-7i16),
            Value::from(7u16),
            Value::from(-7i32),
            Value::from(7u32),
            Value::from(-7i64),
            Value::from(7u64),
            Value::from(7.5f64),
            Value::from("words"),
            Value::from(""),
            Value::from(ObjectPath::try_from("/a/b").unwrap()),
            Value::from(Signature::try_from("a{sv}").unwrap()),
            Value::from(vec![1u8, 2, 3]),
            Value::from(vec![1u64, 2]),
            Value::from(Vec::<u64>::new()),
            Value::from(Vec::<(u8, u64)>::new()),
            Value::from(vec!["one", "", "three"]),
            Value::from(vec![(1u8, 2u64), (3, 4)]),
            Value::from(map),
            Value::from(HashMap::<String, u64>::new()),
            Value::from((1u8, "two", 3u64, (4u8, vec![5u16]))),
            Value::new(Value::from((1u8, Value::new(Value::from(2u64))))),
        ]
    }

    /// A message with `fields`, and 8 bytes of body. Gives where the fields end too.
    fn message(fields: &[(u8, &Value<'_>)], endian: Endian) -> (Vec<u8>, usize) {
        let mut msg = vec![0xEE; MIN_MESSAGE_SIZE];
        for (code, value) in fields {
            msg.resize(msg.len().next_multiple_of(8), 0);
            let ctxt = Context::new_dbus(endian, msg.len());
            msg.extend_from_slice(&to_bytes(ctxt, &(*code, *value)).unwrap());
        }
        let end = msg.len();
        let len = (end - MIN_MESSAGE_SIZE) as u32;
        msg[12..16].copy_from_slice(&match endian {
            Endian::Little => len.to_le_bytes(),
            Endian::Big => len.to_be_bytes(),
        });
        msg.resize(end.next_multiple_of(8), 0);
        msg.extend([0xBB; 8]);
        (msg, end)
    }

    #[test]
    fn unknown_ones_go_and_the_rest_stay() {
        let values = values();
        for endian in ENDIANS {
            for a in &values {
                for b in &values {
                    let known = message(&[(1, a), (9, b)], endian);
                    // Nothing to take out: not a byte changes.
                    assert_eq!(remove(known.0.clone(), known.1, endian).unwrap(), known);
                    for with in [
                        message(&[(10, b), (1, a), (9, b)], endian),
                        message(&[(1, a), (255, b), (9, b)], endian),
                        message(&[(1, a), (9, b), (200, a)], endian),
                        message(
                            &[(77, a), (78, b), (1, a), (10, a), (9, b), (11, b)],
                            endian,
                        ),
                    ] {
                        assert_eq!(
                            remove(with.0, with.1, endian).unwrap(),
                            known,
                            "{a:?} {b:?}"
                        );
                    }
                    let none = message(&[], endian);
                    let (msg, end) = message(&[(10, a), (11, b)], endian);
                    assert_eq!(remove(msg, end, endian).unwrap(), none);
                }
            }
        }
    }

    #[test]
    fn a_variant_holds_one_value() {
        for signature in ["", "yy", "(y)(y)", "z", "a", "(", "a{vs}"] {
            let mut msg = vec![0; MIN_MESSAGE_SIZE];
            msg.extend([10, signature.len() as u8]);
            msg.extend(signature.as_bytes());
            msg.extend([0; 64]);
            assert_eq!(
                remove(msg.clone(), msg.len(), Endian::Little),
                None,
                "{signature}"
            );
        }
    }

    #[test]
    fn variants_in_variants_have_an_end() {
        let mut msg = vec![0; MIN_MESSAGE_SIZE];
        msg.push(10);
        for _ in 0..100_000 {
            msg.extend([1, b'v', 0]);
        }
        assert_eq!(remove(msg.clone(), msg.len(), Endian::Little), None);
    }

    #[test]
    fn damaged_messages_never_panic() {
        let values = values();
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % below as u64) as usize
        };
        let (mut followed, mut refused) = (0, 0);
        for _ in 0..200_000 {
            let endian = ENDIANS[random(2)];
            let (a, b) = (&values[random(values.len())], &values[random(values.len())]);
            let (mut msg, mut end) = message(&[(random(12) as u8, a), (10, b)], endian);
            for _ in 0..=random(4) {
                let at = MIN_MESSAGE_SIZE + random(msg.len() - MIN_MESSAGE_SIZE);
                msg[at] = random(256) as u8;
            }
            if random(4) == 0 {
                end = MIN_MESSAGE_SIZE + random(msg.len());
            }
            match remove(msg, end, endian) {
                Some((msg, end)) => {
                    followed += 1;
                    assert!(end <= msg.len());
                    // What is left has nothing more to take out.
                    assert_eq!(remove(msg.clone(), end, endian), Some((msg, end)));
                }
                None => refused += 1,
            }
        }
        // Both ways were really taken.
        assert!(
            followed > 10_000 && refused > 10_000,
            "{followed} {refused}"
        );
    }
}
