//! The faces offered for a folder in the window, and how one is picked for it.
//!
//! A folder's face is one emoji (see `validate_face` in the core) with, since 5.4.0, one
//! of a few colours by name. Any emoji can be typed or pasted; these are the ones laid
//! out to choose from, each with the colour it is offered in and the words that find
//! it. "Pick for me" orders them for a folder by what the folder is for: by meaning,
//! with the model the folder's own search uses, where that model is on this computer,
//! and by the words they share where it is not. It never starts a download.

use geniuz::embedding::{cosine_similarity, EmbeddingBackend};
use serde::Serialize;

/// Group, then (emoji, colour, words). Written by code point elsewhere and pasted
/// here, so that an emoji that needs U+FE0F to be drawn in colour has it.
pub const CHOICES: &[(&str, &[(&str, &str, &str)])] = &[
    ("Work", &[
        ("💼", "slate", "work job business office career"),
        ("📁", "amber", "folder files documents general everything"),
        ("📝", "amber", "notes writing memo draft jotting"),
        ("📋", "slate", "tasks to-do list checklist clipboard"),
        ("✅", "moss", "done completed approvals finished tasks"),
        ("📅", "coral", "calendar schedule dates meetings appointments"),
        ("⏰", "coral", "deadlines reminders time alarm"),
        ("🎯", "coral", "goals targets objectives focus priorities"),
        ("🧭", "teal", "strategy direction planning roadmap"),
        ("🚀", "plum", "launch project startup release new product"),
        ("💡", "amber", "ideas brainstorming inspiration insights"),
        ("📊", "sky", "reports charts metrics analytics numbers review"),
        ("📈", "moss", "growth sales trends results revenue"),
        ("💰", "amber", "money finance budget costs expenses"),
        ("🧾", "slate", "receipts invoices bills taxes"),
        ("💳", "sky", "payments cards billing subscriptions"),
        ("🧮", "slate", "accounting bookkeeping calculations"),
        ("🤝", "amber", "clients customers partners deals agreements"),
        ("📣", "coral", "marketing announcements campaigns promotion"),
        ("🏷️", "coral", "pricing rates labels tags offers"),
        ("📦", "amber", "orders inventory shipping supplies packages"),
        ("✉️", "sky", "email mail letters correspondence"),
        ("💬", "sky", "conversations messages chat feedback"),
        ("📞", "moss", "calls phone support contacts"),
        ("👥", "sky", "team people colleagues staff group"),
        ("👋", "amber", "welcome onboarding introductions getting started hello"),
        ("🗣️", "sky", "standup meetings discussion daily check-in talking"),
        ("🧑‍💼", "slate", "management hiring human resources leadership"),
        ("⚖️", "slate", "legal law contracts compliance policy"),
        ("🔒", "slate", "private confidential passwords security"),
        ("🛡️", "sky", "insurance protection safety risk"),
        ("🛠️", "slate", "maintenance repairs operations fixes"),
        ("🐛", "moss", "bugs defects software problems to fix"),
        ("⚙️", "slate", "systems process settings how things work"),
        ("🗂️", "slate", "records archive filing reference"),
    ]),
    ("Knowing", &[
        ("🧠", "rose", "memory thinking knowledge mind"),
        ("📚", "coral", "reading books library study"),
        ("🎓", "sky", "learning courses education training grants scholarships"),
        ("🔍", "sky", "research search investigation questions"),
        ("🧪", "plum", "experiments tests science trials"),
        ("✍️", "amber", "writing essays blog drafts"),
        ("🗞️", "slate", "news articles press"),
        ("🎤", "plum", "talks speaking presentations interviews"),
        ("💻", "slate", "code programming software engineering"),
        ("🌐", "sky", "website internet online web"),
        ("📱", "slate", "phone apps mobile"),
        ("🤖", "teal", "assistant automation artificial intelligence robots"),
        ("🧩", "moss", "problems puzzles pieces to fit together"),
        ("🔮", "plum", "future forecasts predictions someday"),
        ("🕰️", "slate", "history past timeline"),
        ("❓", "slate", "questions unknown help unsorted"),
    ]),
    ("Places", &[
        ("🏠", "amber", "home house household"),
        ("🏡", "moss", "property homes rental tenants real estate cabin"),
        ("🏢", "slate", "office company building"),
        ("🏨", "sky", "hotel lodging reservations guests bookings"),
        ("🏫", "amber", "school classes"),
        ("🏥", "coral", "hospital doctor medical appointments"),
        ("🛒", "moss", "shopping groceries purchases store"),
        ("🍽️", "coral", "restaurants dining meals out"),
        ("🌍", "moss", "world international countries abroad"),
        ("✈️", "sky", "flights travel trips"),
        ("🧳", "amber", "trips packing travel plans vacation"),
        ("🗺️", "moss", "maps places routes itinerary"),
        ("🚗", "coral", "car driving vehicles commute"),
        ("🏔️", "sky", "mountains hiking alpine snow resort"),
        ("⛷️", "sky", "skiing ski winter sports slopes"),
        ("🏖️", "amber", "beach holiday coast seaside"),
    ]),
    ("Life", &[
        ("❤️", "rose", "family love personal relationships"),
        ("👨‍👩‍👧", "rose", "family parents children household"),
        ("🧒", "amber", "kids children parenting"),
        ("🐾", "amber", "pets dog cat animals vet"),
        ("🌱", "moss", "garden plants growing seeds allotment"),
        ("🌳", "moss", "trees outdoors nature park forest"),
        ("🏕️", "moss", "camping fishing hiking outdoors trips"),
        ("🌸", "rose", "flowers spring beauty"),
        ("🍳", "amber", "cooking recipes kitchen food"),
        ("🍞", "amber", "baking bread sourdough pastry"),
        ("☕", "amber", "coffee morning routine"),
        ("🍷", "plum", "wine drinks dinners tasting"),
        ("🏃", "coral", "running fitness exercise training"),
        ("🧘", "plum", "wellbeing meditation yoga calm therapy"),
        ("🙏", "plum", "faith church prayer gratitude community"),
        ("💊", "rose", "health medicine prescriptions"),
        ("🎵", "plum", "music songs playlists"),
        ("🎬", "slate", "film movies video"),
        ("🎨", "rose", "design art creative drawing"),
        ("📷", "slate", "photos photography pictures"),
        ("🎮", "plum", "games play"),
        ("⚽", "moss", "sports football soccer"),
        ("🎁", "rose", "gifts birthdays presents occasions"),
        ("🎉", "plum", "events parties celebrations"),
        ("🛏️", "sky", "sleep rest bedrooms linens"),
        ("🧹", "teal", "cleaning chores housekeeping"),
        ("🔑", "amber", "keys access check-in owners"),
    ]),
    ("Signs", &[
        ("⭐", "amber", "favourites starred best important"),
        ("📌", "coral", "pinned keep in view"),
        ("🔥", "coral", "urgent hot priority now"),
        ("⚡", "amber", "quick fast energy"),
        ("🔔", "amber", "alerts notifications reminders"),
        ("🚧", "amber", "in progress unfinished under construction"),
        ("♻️", "moss", "recycling reuse sustainability"),
        ("☀️", "amber", "summer day weather sun"),
        ("🌙", "plum", "night evening dreams"),
        ("❄️", "sky", "winter snow cold"),
        ("🌊", "sky", "ocean water sea"),
        ("🌈", "rose", "joy colour hope"),
        ("🍋", "amber", "fresh lemon zest"),
        ("🪴", "moss", "house plants desk"),
        ("🧰", "slate", "toolbox kit utilities"),
        ("🪙", "amber", "savings coins investments"),
    ]),
];

#[derive(Serialize)]
pub struct FaceChoice {
    pub emoji: &'static str,
    pub tint: &'static str,
    pub words: &'static str,
}

#[derive(Serialize)]
pub struct FaceGroup {
    pub name: &'static str,
    pub choices: Vec<FaceChoice>,
}

#[derive(Serialize)]
pub struct FaceChoices {
    /// The colours, in the order they are offered: the core's list.
    pub tints: Vec<&'static str>,
    pub groups: Vec<FaceGroup>,
}

pub fn choices() -> FaceChoices {
    FaceChoices {
        tints: geniuz::folders::TINTS.to_vec(),
        groups: CHOICES
            .iter()
            .map(|(name, all)| FaceGroup {
                name,
                choices: all.iter().map(|&(emoji, tint, words)| FaceChoice { emoji, tint, words }).collect(),
            })
            .collect(),
    }
}

/// Every choice, in the order offered.
pub fn all() -> Vec<(&'static str, &'static str, &'static str)> {
    CHOICES.iter().flat_map(|(_, all)| all.iter().copied()).collect()
}

/// A word as it is compared: lower case, letters and digits only, and without the
/// "s" that makes an English plural, so "Recipes" meets "recipe".
fn stem(word: &str) -> String {
    let w: String = word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    match w.strip_suffix('s') {
        Some(short) if short.chars().count() >= 3 && !short.ends_with('s') => short.to_string(),
        _ => w,
    }
}

fn stems(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).map(stem).filter(|w| w.chars().count() >= 3).collect()
}

/// How many of a choice's words the folder's name and description hold. A word in the
/// name counts for more than one in the description: the name is what the folder is.
fn shared_words(name: &[String], description: &[String], words: &str) -> f32 {
    stems(words)
        .iter()
        .map(|w| if name.contains(w) { 1.0 } else if description.contains(w) { 0.4 } else { 0.0 })
        .sum()
}

/// A number from a folder's ID, the same each time: what puts the choices in an order
/// of the folder's own where nothing else tells them apart.
fn from_id(uuid: &str) -> usize {
    let mut h: u32 = 0x811c9dc5;
    for b in uuid.to_lowercase().bytes() {
        h = (h ^ b as u32).wrapping_mul(0x01000193);
    }
    h as usize
}

/// The choices' own meanings, kept while the same model answers: two models' numbers
/// can't be compared, so a change of model starts again.
static MEANINGS: std::sync::Mutex<Option<(String, Vec<Vec<f32>>)>> = std::sync::Mutex::new(None);

fn meanings(model: &dyn EmbeddingBackend) -> Option<Vec<Vec<f32>>> {
    let mut kept = MEANINGS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((name, vectors)) = kept.as_ref() {
        if name == model.name() {
            return Some(vectors.clone());
        }
    }
    let vectors: Vec<Vec<f32>> = all().iter().map(|(_, _, words)| model.embed(words)).collect::<Result<_, _>>().ok()?;
    *kept = Some((model.name().to_string(), vectors.clone()));
    Some(vectors)
}

/// How much a shared word adds to a likeness of meaning (which runs from about 0.1 for
/// unrelated things to about 0.7 for the same thing in other words).
const WORD_WEIGHT: f32 = 0.25;

/// Every choice, as an index into [`all`], best first for this folder. With a model,
/// by meaning and shared words together; without one, by shared words; and where
/// nothing tells two apart, in an order drawn from the folder's ID, so that folders
/// nobody described still get faces that differ.
pub fn ranked(name: &str, description: &str, uuid: &str, model: Option<&dyn EmbeddingBackend>) -> Vec<usize> {
    let every = all();
    let (name_words, description_words) = (stems(name), stems(description));
    let asked = if description.trim().is_empty() { name.trim().to_string() } else { format!("{}. {}", name.trim(), description.trim()) };
    // A model that embeds nothing (the search model not fetched yet) fails at the first
    // word it is given, and is no model.
    let likeness: Option<Vec<f32>> = model.and_then(|m| {
        let theirs = meanings(m)?;
        let mine = m.embed(&asked).ok()?;
        Some(theirs.iter().map(|v| cosine_similarity(&mine, v)).collect())
    });
    let start = from_id(uuid);
    let n = every.len();
    let mut order: Vec<(usize, f32)> = (0..n)
        .map(|i| {
            let words = shared_words(&name_words, &description_words, every[i].2);
            (i, likeness.as_ref().map_or(0.0, |l| l[i]) + WORD_WEIGHT * words)
        })
        .collect();
    // Ties (all of them, with no model and no shared word) fall in the folder's own order.
    order.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| ((a.0 + n - start % n) % n).cmp(&((b.0 + n - start % n) % n)))
    });
    order.into_iter().map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every face on offer is one the core takes, each once, each with a colour the
    /// core names and words to find it by.
    #[test]
    fn every_face_on_offer_is_one_the_core_takes() {
        let every = all();
        assert!(every.len() >= 100, "{} faces", every.len());
        let mut seen = std::collections::HashSet::new();
        for (emoji, tint, words) in &every {
            assert_eq!(geniuz::folders::validate_face(emoji).as_deref(), Ok(*emoji), "{emoji} ({words})");
            assert!(seen.insert(*emoji), "{emoji} is offered twice");
            assert!(geniuz::folders::TINTS.contains(tint), "{emoji}: {tint} is no colour");
            assert!(words.split(' ').count() >= 2, "{emoji}: {words:?}");
            assert_eq!(*words, words.to_lowercase().trim(), "{emoji}: words are lower case");
        }
        // What is drawn as a plain sign without U+FE0F has it: these are the ones here.
        for plain in ['\u{2709}', '\u{2696}', '\u{2699}', '\u{2708}', '\u{2764}', '\u{2600}', '\u{2744}', '\u{267B}', '\u{270D}', '\u{26F7}',
                      '\u{1F5C2}', '\u{1F5DE}', '\u{1F6E0}', '\u{1F3D4}', '\u{1F3D6}', '\u{1F5FA}', '\u{1F37D}', '\u{1F6CF}', '\u{1F3F7}', '\u{1F570}', '\u{1F6E1}', '\u{1F5E3}', '\u{1F3D5}'] {
            let it = every.iter().find(|(e, _, _)| e.starts_with(plain)).unwrap_or_else(|| panic!("{plain} is not on offer"));
            assert!(it.0.ends_with('\u{FE0F}'), "{} would be drawn as a plain sign", it.0);
        }
        let offered = choices();
        assert_eq!(offered.tints, geniuz::folders::TINTS);
        assert_eq!(offered.groups.iter().map(|g| g.choices.len()).sum::<usize>(), every.len());
    }

    fn top(name: &str, description: &str) -> &'static str {
        all()[ranked(name, description, "13625F6B-0000-4000-8000-000000000000", None)[0]].0
    }

    /// With no model, a folder is given the face whose words its name holds; its
    /// description counts for less than its name; and plurals meet.
    #[test]
    fn without_a_model_a_face_is_picked_by_the_words_it_shares() {
        assert_eq!(top("Garden", ""), "🌱");
        assert_eq!(top("Recipes", ""), "🍳");
        assert_eq!(top("recipe", ""), "🍳");
        assert_eq!(top("Clients", "Who we work with."), "🤝");
        assert_eq!(top("Q1 planning", "Goals for the quarter, the budget, and who owns what."), "🧭");
        assert_eq!(top("Notes", "about the garden"), "📝", "the name counts for more than the description");
        assert_eq!(top("Miscellany", "what was planted in the garden"), "🌱", "a description is read when the name says nothing");
        // Punctuation and case are nothing.
        assert_eq!(top("  TRAVEL!! ", ""), top("travel", ""));
    }

    /// Every choice is in the order once, whatever is asked; a folder nobody described
    /// gets an order of its own, the same each time, and two such folders differ.
    #[test]
    fn the_order_holds_every_choice_once_and_is_the_folders_own() {
        let n = all().len();
        for (name, description, uuid) in [("Garden", "", "a"), ("", "", ""), ("Zzyzx", "qwfp", "13625F6B"), ("s", "ss sss", "x")] {
            let mut order = ranked(name, description, uuid, None);
            assert_eq!(order.len(), n);
            order.sort_unstable();
            assert_eq!(order, (0..n).collect::<Vec<_>>(), "{name:?}");
        }
        let plain = |uuid: &str| ranked("Zzyzx", "", uuid, None);
        assert_eq!(plain("13625F6B-0000-4000-8000-000000000000"), plain("13625f6b-0000-4000-8000-000000000000"));
        let firsts: std::collections::HashSet<usize> = (0..40).map(|i| plain(&format!("{i:08X}-0000-4000-8000-000000000000"))[0]).collect();
        assert!(firsts.len() >= 20, "40 folders nobody described share {} first faces", firsts.len());
        // The order after the first goes on round the list, so asking again gives another.
        let order = plain("13625F6B-0000-4000-8000-000000000000");
        assert_eq!(order[1], (order[0] + 1) % n);
    }

    /// A model that knows two things: gardens and money. Its numbers are used, shared
    /// words are added to them, and a model that can't embed is no model.
    struct Toy;
    impl EmbeddingBackend for Toy {
        fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
            let has = |words: &[&str]| words.iter().any(|w| text.to_lowercase().contains(w)) as u8 as f32;
            Ok(vec![has(&["garden", "plant", "vegetable", "seed"]), has(&["money", "budget", "finance", "ledger"]), 0.05])
        }
        fn name(&self) -> &str { "toy" }
    }

    #[test]
    fn with_a_model_a_face_is_picked_by_meaning() {
        let pick = |name: &str, description: &str, model: Option<&dyn EmbeddingBackend>| {
            all()[ranked(name, description, "13625F6B-0000-4000-8000-000000000000", model)[0]].0
        };
        // No word of "Vegetable patch" is any choice's word: only the model finds the garden.
        assert_eq!(pick("Vegetable patch", "", Some(&Toy)), "🌱");
        assert_ne!(pick("Vegetable patch", "", None), "🌱");
        assert_eq!(pick("Ledger", "", Some(&Toy)), "💰");
        // A model that embeds nothing (the search model not fetched yet) is passed over.
        assert_eq!(pick("Garden", "", Some(&geniuz::embedding::NotHereYet)), "🌱");
        assert_eq!(pick("Vegetable patch", "", Some(&geniuz::embedding::NotHereYet)), pick("Vegetable patch", "", None));
    }
}
