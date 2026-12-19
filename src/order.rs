//! What is asked of Suno for a work or a trial, and the record of it.
//!
//! An order costs credits, and a run can end before its songs come: the window
//! is closed, the network goes, the person presses Stop. So every order is
//! written down before it is sent, under what it asks for; a run asking for the
//! same thing again picks the order up rather than paying for another.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::auth::random;
use crate::protocol::{Invocation, Quota};
use crate::web::Failure;
use crate::words::Words;

/// The most Suno takes, in characters.
const LONGEST_STYLE: usize = 1000;
const LONGEST_LYRICS: usize = 5000;
const LONGEST_TITLE: usize = 200;
/// The lengths Suno takes, in seconds.
const SHORTEST: f64 = 15.0;
const LONGEST: f64 = 360.0;

/// How long Suno remembers an order's key, less an hour: past it the same key
/// would make, and charge for, new songs.
const REMEMBERED: i64 = 23 * 3600;
/// How long songs that were ordered and never collected are still offered.
const COLLECTED_WITHIN: i64 = 7 * 24 * 3600;

/// The first of `roles`, comma-separated, that has a text among `bodies`.
fn body<'a>(bodies: &'a Value, roles: &str) -> Option<&'a str> {
    roles
        .split(',')
        .filter_map(|role| bodies[role.trim()].as_str())
        .map(str::trim)
        .find(|text| !text.is_empty())
}

/// A length as a work says it: `233`, `"233"`, `"3:53"`, `"1:02:03"`.
fn seconds(value: &Value) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return (number > 0.0).then_some(number);
    }
    let mut total = 0.0;
    for part in value.as_str()?.trim().split(':') {
        total = total * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    (total.is_finite() && total > 0.0).then_some(total)
}

/// The arguments of `audio-create`, without the key and the workspace.
pub fn arguments(call: &Invocation, words: Words) -> Result<Map<String, Value>, Failure> {
    let subject = &call.subject;
    let style_roles = call.text("style_roles");
    let lyrics_roles = call.text("lyrics_roles");
    let refused = |said: String| Err(Failure::Local(said));

    let (style, lyrics, title) = if subject["trial"].is_object() {
        let trial = &subject["trial"];
        let source = &subject["source"];
        let moved = trial["body"].as_str().unwrap_or_default().trim();
        let of_source = |roles: &str| body(&source["bodies"], roles);
        // A trial that reworks the words keeps the song's style; any other
        // trial is a style, sung with the words of what it reworks.
        let moves_words = lyrics_roles
            .split(',')
            .any(|role| source["version"]["role"].as_str() == Some(role.trim()));
        let (style, lyrics) = if moves_words {
            (of_source(style_roles), Some(moved))
        } else {
            let own = body(&subject["bodies"], lyrics_roles);
            (Some(moved), of_source(lyrics_roles).or(own))
        };
        let name = source["title"]
            .as_str()
            .or_else(|| subject["title"].as_str())
            .unwrap_or_default();
        let title = match trial["angle"].as_str().map(str::trim) {
            Some(angle) if !angle.is_empty() => format!("{name} - {angle}"),
            _ => name.to_owned(),
        };
        (style, lyrics, title)
    } else {
        (
            body(&subject["bodies"], style_roles),
            body(&subject["bodies"], lyrics_roles),
            subject["title"].as_str().unwrap_or_default().to_owned(),
        )
    };

    let Some(style) = style.filter(|style| !style.is_empty()) else {
        return refused(words.no_style(style_roles));
    };
    let lyrics = lyrics.filter(|lyrics| !lyrics.is_empty());
    let instrumental = match call.text("instrumental") {
        "always" => true,
        "never" => false,
        _ => lyrics.is_none(),
    };
    let length = style.chars().count();
    if length > LONGEST_STYLE {
        return refused(words.style_too_long(length, LONGEST_STYLE));
    }

    let mut asked = Map::new();
    asked.insert("style".into(), json!(style));
    asked.insert("instrumental".into(), json!(instrumental));
    if !instrumental {
        let Some(lyrics) = lyrics else {
            return refused(words.no_lyrics());
        };
        let length = lyrics.chars().count();
        if length > LONGEST_LYRICS {
            return refused(words.lyrics_too_long(length, LONGEST_LYRICS));
        }
        asked.insert("lyrics".into(), json!(lyrics));
        if let voice @ ("female" | "male") = call.text("voice") {
            asked.insert("vocal_gender".into(), json!(voice));
        }
    }
    let title: String = title.trim().chars().take(LONGEST_TITLE).collect();
    if !title.is_empty() {
        asked.insert("title".into(), json!(title));
    }
    let aimed = |meta: &Value| seconds(&meta[call.text("duration_field")]);
    if let Some(aim) = aimed(&subject["source"]["meta"]).or_else(|| aimed(&subject["meta"])) {
        asked.insert(
            "duration".into(),
            json!(aim.clamp(SHORTEST, LONGEST).round() as u64),
        );
        // A song that runs a little over ends as it should rather than being
        // cut off; kilna marks one that strays.
        asked.insert("duration_strict".into(), json!(false));
    }
    if !call.text("model").is_empty() {
        asked.insert("model".into(), json!(call.text("model")));
    }
    if call.flag("max_mode") {
        asked.insert("max_mode".into(), json!(true));
    }
    if !call.text("negative_style").is_empty() {
        asked.insert("negative_style".into(), json!(call.text("negative_style")));
    }
    let mut controls = Map::new();
    for key in ["weirdness", "style_influence"] {
        if let Some(share) = call.number(key) {
            controls.insert(key.into(), json!(share.clamp(0.0, 100.0) / 100.0));
        }
    }
    if let Ok(variety) = call.text("variety").parse::<u8>() {
        controls.insert("variety".into(), json!(variety));
    }
    if !controls.is_empty() {
        asked.insert("controls".into(), Value::Object(controls));
    }
    Ok(asked)
}

/// An order on its way: its key, and the songs once Suno has named them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub key: String,
    /// When it was written down, in seconds since 1970.
    pub at: i64,
    #[serde(default)]
    pub clips: Vec<String>,
    /// What it cost, as the account's balance said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<Quota>,
    #[serde(skip)]
    file: PathBuf,
}

impl Order {
    /// The order for `asked` on `subject`: the one already on its way, or a
    /// new one.
    pub fn of(
        machine: &Path,
        subject: &str,
        asked: &Map<String, Value>,
        workspace: &str,
        now: i64,
    ) -> Result<Self, Failure> {
        let whole = json!([subject, asked, workspace]).to_string();
        let name: String = Sha256::digest(whole.as_bytes())
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let file = machine.join("orders").join(format!("{name}.json"));
        let kept: Option<Self> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        if let Some(kept) = kept {
            let good_for = if kept.clips.is_empty() {
                REMEMBERED
            } else {
                COLLECTED_WITHIN
            };
            if now - kept.at < good_for {
                return Ok(Self { file, ..kept });
            }
        }
        Ok(Self {
            key: format!("kilna-{}", random(16)?),
            at: now,
            clips: Vec::new(),
            spent: None,
            file,
        })
    }

    /// Write it down. An order that cannot be is not sent: a song paid for
    /// and lost is worse than one not made.
    pub fn keep(&self) -> Result<(), Failure> {
        let said = |cause: std::io::Error| Failure::Local(cause.to_string());
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder).map_err(said)?;
        }
        let text =
            serde_json::to_string(self).map_err(|cause| Failure::Local(cause.to_string()))?;
        let landing = self.file.with_extension("part");
        std::fs::write(&landing, text).map_err(said)?;
        std::fs::rename(&landing, &self.file).map_err(said)
    }

    /// Its songs are offered, or none will come: the next run orders anew.
    pub fn close(&self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::manifest;

    /// A call as kilna makes it: the manifest's defaults under what is set.
    pub(crate) fn call(subject: Value, set: Value) -> Invocation {
        let mut settings = Map::new();
        for one in manifest()["settings"].as_array().unwrap() {
            if let Some(default) = one.get("default") {
                settings.insert(one["key"].as_str().unwrap().into(), default.clone());
            }
        }
        settings.extend(set.as_object().unwrap().clone());
        serde_json::from_value(json!({
            "command": "generate", "target": "work", "subject": subject, "settings": settings,
        }))
        .unwrap()
    }

    fn asked(subject: Value, set: Value) -> Map<String, Value> {
        arguments(&call(subject, set), Words::En).unwrap()
    }

    fn refused(subject: Value, set: Value) -> String {
        match arguments(&call(subject, set), Words::En) {
            Err(Failure::Local(said)) => said,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn a_song_is_sent_with_its_words_and_its_length() {
        let song = json!({
            "title": "Tide", "meta": { "duration": "3:53" },
            "bodies": { "lyrics": "[Verse]\nSalt", "style": " slow folk " },
        });
        assert_eq!(
            Value::Object(asked(song, json!({}))),
            json!({
                "style": "slow folk", "lyrics": "[Verse]\nSalt", "instrumental": false,
                "title": "Tide", "duration": 233, "duration_strict": false,
            })
        );
    }

    #[test]
    fn a_track_without_words_is_an_instrumental() {
        let track = json!({ "title": "Harbour", "bodies": { "suno_prompt": "deep techno" } });
        let sent = asked(track.clone(), json!({}));
        assert_eq!(sent["instrumental"], true);
        assert_eq!(sent["style"], "deep techno");
        assert!(!sent.contains_key("lyrics") && !sent.contains_key("duration"));
        assert!(refused(track, json!({ "instrumental": "never" })).contains("no lyrics"));
    }

    #[test]
    fn lyrics_are_never_sent_with_an_instrumental() {
        let song = json!({ "title": "Tide", "bodies": { "lyrics": "Salt", "style": "folk" } });
        let sent = asked(song, json!({ "instrumental": "always", "voice": "female" }));
        assert!(!sent.contains_key("lyrics") && !sent.contains_key("vocal_gender"));
    }

    #[test]
    fn what_is_set_is_sent_and_what_is_not_is_left_to_suno() {
        let song = json!({ "title": "Tide", "bodies": { "lyrics": "Salt", "style": "folk" } });
        let sent = asked(
            song.clone(),
            json!({
                "model": "v6-wild", "max_mode": true, "weirdness": 65, "variety": "3",
                "negative_style": "polka", "voice": "female",
            }),
        );
        assert_eq!(sent["controls"], json!({ "weirdness": 0.65, "variety": 3 }));
        assert_eq!(sent["model"], "v6-wild");
        assert_eq!(sent["max_mode"], true);
        assert_eq!(sent["negative_style"], "polka");
        assert_eq!(sent["vocal_gender"], "female");
        let plain = asked(song, json!({}));
        for key in [
            "controls",
            "model",
            "max_mode",
            "negative_style",
            "vocal_gender",
        ] {
            assert!(!plain.contains_key(key), "{key} is Suno's own");
        }
    }

    #[test]
    fn a_trial_is_a_style_sung_with_the_words_of_what_it_reworks() {
        let trial = json!({
            "title": "Tempos", "bodies": {}, "meta": {},
            "trial": { "id": "t", "angle": "slower", "body": "folk, 60 BPM" },
            "source": {
                "title": "Tide", "meta": { "duration": 200 },
                "bodies": { "lyrics": "Salt", "style": "folk" }, "version": { "role": "style" },
            },
        });
        let sent = asked(trial.clone(), json!({}));
        assert_eq!(sent["style"], "folk, 60 BPM");
        assert_eq!(sent["lyrics"], "Salt");
        assert_eq!(sent["title"], "Tide - slower");
        assert_eq!(sent["duration"], 200);

        let mut words = trial;
        words["trial"]["body"] = json!("Salt and rope");
        words["source"]["version"]["role"] = json!("lyrics");
        let sent = asked(words, json!({}));
        assert_eq!(sent["style"], "folk");
        assert_eq!(sent["lyrics"], "Salt and rope");
    }

    #[test]
    fn what_suno_would_refuse_is_said_before_anything_is_sent() {
        assert!(refused(json!({ "title": "Tide", "bodies": {} }), json!({})).contains("style"));
        let long = json!({ "title": "Tide", "bodies": { "style": "я".repeat(1001) } });
        assert!(refused(long, json!({})).contains("1001"));
        let fits = json!({ "title": "Tide", "bodies": { "style": "я".repeat(1000) } });
        assert_eq!(asked(fits, json!({}))["instrumental"], true);
    }

    #[test]
    fn a_length_is_read_as_people_write_it() {
        assert_eq!(seconds(&json!(233)), Some(233.0));
        assert_eq!(seconds(&json!("5:55")), Some(355.0));
        assert_eq!(seconds(&json!("1:00:05")), Some(3605.0));
        for none in [json!(""), json!("about four"), json!(0), json!(null)] {
            assert_eq!(seconds(&none), None);
        }
        let long =
            json!({ "title": "", "meta": { "duration": "9:00" }, "bodies": { "style": "x" } });
        assert_eq!(asked(long, json!({}))["duration"], 360);
    }

    #[test]
    fn the_same_order_is_picked_up_and_another_is_new() {
        let machine = tempfile::tempdir().unwrap();
        let of = |style: &str, now: i64| {
            let mut asked = Map::new();
            asked.insert("style".into(), json!(style));
            Order::of(machine.path(), "w1", &asked, "", now).unwrap()
        };
        let mut first = of("folk", 1000);
        first.keep().unwrap();
        assert_eq!(of("folk", 2000).key, first.key);
        assert_ne!(of("techno", 2000).key, first.key);
        // Suno has forgotten the key by then: it would make the songs again.
        assert_ne!(of("folk", 1000 + REMEMBERED).key, first.key);

        first.clips = vec!["c".into()];
        first.keep().unwrap();
        assert_eq!(of("folk", 1000 + REMEMBERED).clips, ["c"]);
        first.close();
        assert_ne!(of("folk", 2000).key, first.key);
    }
}
