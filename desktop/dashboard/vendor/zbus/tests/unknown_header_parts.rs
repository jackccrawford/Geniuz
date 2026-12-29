//! A message whose header holds something this version doesn't know (a field, a flag) must not
//! end the connection: the D-Bus specification asks for both to be ignored (RUSTSEC-2026-0724).
#![cfg(all(unix, feature = "p2p"))]

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

use zbus::{Message, connection, message::Type};

struct Echo;

#[zbus::interface(name = "test.Echo")]
impl Echo {
    fn say(&self, words: &str) -> String {
        words.to_string()
    }
}

/// An ordinary call to `Echo`, as bytes.
fn call(words: &str) -> Vec<u8> {
    Message::method_call("/echo", "Say")
        .unwrap()
        .interface("test.Echo")
        .unwrap()
        .build(&words)
        .unwrap()
        .data()
        .to_vec()
}

/// The same call with `field` put after the header's own fields.
fn with_field(mut msg: Vec<u8>, field: &[u8]) -> Vec<u8> {
    assert_eq!(msg[0], b'l');
    let len = u32::from_le_bytes(msg[12..16].try_into().unwrap()) as usize;
    let old_end = 16 + len;
    let body = msg.split_off(old_end.next_multiple_of(8));
    msg.truncate(old_end);
    msg.resize(old_end.next_multiple_of(8), 0);
    msg.extend_from_slice(field);
    let new_len = (msg.len() - 16) as u32;
    msg[12..16].copy_from_slice(&new_len.to_le_bytes());
    msg.resize(msg.len().next_multiple_of(8), 0);
    msg.extend(body);
    msg
}

fn with_flag(mut msg: Vec<u8>, flag: u8) -> Vec<u8> {
    msg[2] |= flag;
    msg
}

/// Reads one message, or gives what stopped it.
fn read_one(peer: &mut UnixStream) -> std::io::Result<Vec<u8>> {
    let mut msg = vec![0; 16];
    peer.read_exact(&mut msg)?;
    let body = u32::from_le_bytes(msg[4..8].try_into().unwrap()) as usize;
    let fields = u32::from_le_bytes(msg[12..16].try_into().unwrap()) as usize;
    let mut rest = vec![0; (16 + fields).next_multiple_of(8) + body - 16];
    peer.read_exact(&mut rest)?;
    msg.extend(rest);
    Ok(msg)
}

/// Sends `odd`, then an ordinary call, and waits until each call that asks for an answer has one.
/// Gives how many answers came.
fn answers_after(odd: Vec<u8>) -> Result<usize, String> {
    let (ours, mut peer) = UnixStream::pair().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let ours = async_io::Async::new(ours).unwrap();
    let _connection = zbus::block_on(async {
        connection::Builder::authenticated_socket(ours, zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at("/echo", Echo)
            .unwrap()
            .build()
            .await
            .unwrap()
    });
    let plain = call("still here");
    let mut waiting = vec![plain[8..12].to_vec()];
    if odd[2] & 1 == 0 {
        waiting.push(odd[8..12].to_vec());
    }
    let calls = waiting.len();
    peer.write_all(&odd).unwrap();
    peer.write_all(&plain).map_err(|e| e.to_string())?;
    while !waiting.is_empty() {
        let got = read_one(&mut peer).map_err(|e| format!("no answer: {e}"))?;
        assert_eq!(got[1], Type::MethodReturn as u8);
        // The answer's reply-serial field: code 5, signature "u", then the serial.
        waiting.retain(|serial| {
            let mut field = vec![5, 1, b'u', 0];
            field.extend(serial);
            !got.windows(8).any(|w| w == field)
        });
    }
    Ok(calls)
}

#[test]
fn an_ordinary_call_is_answered() {
    assert_eq!(answers_after(call("first")), Ok(2));
}

#[test]
fn unknown_fields_are_ignored() {
    let long = {
        let mut f = vec![200, 1, b's', 0];
        f.extend(5u32.to_le_bytes());
        f.extend(b"hello\0");
        f
    };
    let array = {
        let mut f = vec![77, 2, b'a', b'u', 0, 0, 0, 0];
        f.extend(8u32.to_le_bytes());
        f.extend([1, 0, 0, 0, 2, 0, 0, 0]);
        f
    };
    for (what, field) in [
        ("a number", vec![10, 1, b'u', 0, 7, 0, 0, 0]),
        ("the last code", vec![255, 1, b'y', 0, 1]),
        ("words", long),
        ("a list", array),
        (
            "a file handle nobody sent",
            vec![11, 1, b'h', 0, 9, 0, 0, 0],
        ),
        ("a value in a value", vec![12, 1, b'v', 0, 1, b'y', 0, 3]),
    ] {
        // The odd call is answered too: only the unknown field is left out.
        assert_eq!(
            answers_after(with_field(call("first"), &field)),
            Ok(2),
            "{what}"
        );
    }
}

#[test]
fn unknown_flags_are_ignored() {
    for flag in [0x8, 0x10, 0x20, 0x40, 0x80, 0xf8] {
        assert_eq!(
            answers_after(with_flag(call("first"), flag)),
            Ok(2),
            "{flag:#x}"
        );
    }
    // A known flag beside an unknown one still counts: 0x1 asks for no answer.
    assert_eq!(answers_after(with_flag(call("first"), 0x9)), Ok(1));
}

#[test]
fn a_field_with_code_0_is_still_refused() {
    // The specification calls 0 invalid, not unknown.
    assert!(answers_after(with_field(call("first"), &[0, 1, b'u', 0, 7, 0, 0, 0])).is_err());
}

/// The same over a real message bus: another program of the same person sends a service a call
/// with an unknown flag, which dbus-daemon passes on.
///
/// `dbus-run-session -- cargo test --features p2p --test unknown_header_parts -- --ignored`
#[test]
#[ignore = "needs a session bus"]
fn a_service_on_a_real_bus_still_answers() {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let path = address
        .split([':', ','])
        .find_map(|part| part.strip_prefix("path="))
        .unwrap();
    let _service = zbus::block_on(async {
        connection::Builder::session()
            .unwrap()
            .name("test.Echo")
            .unwrap()
            .serve_at("/echo", Echo)
            .unwrap()
            .build()
            .await
            .unwrap()
    });

    let mut peer = UnixStream::connect(path).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    // EXTERNAL without an identity: the bus takes it from the socket.
    peer.write_all(b"\0AUTH EXTERNAL\r\nDATA\r\nBEGIN\r\n")
        .unwrap();
    let mut lines = 0;
    while lines < 2 {
        let mut byte = [0];
        peer.read_exact(&mut byte).unwrap();
        lines += usize::from(byte[0] == b'\n');
    }
    let hello = Message::method_call("/org/freedesktop/DBus", "Hello")
        .unwrap()
        .destination("org.freedesktop.DBus")
        .unwrap()
        .interface("org.freedesktop.DBus")
        .unwrap()
        .build(&())
        .unwrap();
    peer.write_all(hello.data()).unwrap();

    let to_service = || {
        Message::method_call("/echo", "Say")
            .unwrap()
            .destination("test.Echo")
            .unwrap()
            .interface("test.Echo")
            .unwrap()
            .build(&"words")
            .unwrap()
            .data()
            .to_vec()
    };
    for (what, odd) in [
        ("plain", to_service()),
        ("flag", with_flag(to_service(), 0x8)),
    ] {
        for msg in [odd, to_service()] {
            peer.write_all(&msg).unwrap();
            let mut field = vec![5, 1, b'u', 0];
            field.extend(&msg[8..12]);
            loop {
                let got = read_one(&mut peer).unwrap_or_else(|e| panic!("{what}: no answer: {e}"));
                if got.windows(8).any(|w| w == field) {
                    assert_eq!(got[1], Type::MethodReturn as u8, "{what}");
                    break;
                }
            }
        }
    }
}
