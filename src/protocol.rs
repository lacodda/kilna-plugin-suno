//! What kilna hands the plugin, and what the plugin hands back.
//!
//! kilna's plugin protocol 1: `--manifest` prints what the plugin offers,
//! `run` reads one invocation from stdin and prints one outcome to stdout. The
//! takes a run offers wait in kilna until the person keeps one (kilna v0.231);
//! a kept one is fetched by running the same command with `fetch`. The account
//! the plugin works on is signed in to from kilna's settings (kilna v0.240).

use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The protocol this plugin speaks.
const PROTOCOL_VERSION: u32 = 1;

/// The command on a work, and the one on a trial of an experiment.
pub const GENERATE: &str = "generate";
pub const GENERATE_TRIAL: &str = "generate_trial";

/// How long a run may take, in seconds: two songs take a minute or two, and
/// Suno's queue as long again.
const ALLOWANCE: u32 = 1500;

/// What `--manifest` prints.
pub fn manifest() -> Value {
    json!({
        "protocol_version": PROTOCOL_VERSION,
        "name": "Suno",
        "version": env!("CARGO_PKG_VERSION"),
        "repository": env!("CARGO_PKG_REPOSITORY"),
        "description": "Makes a song's takes in Suno from its style and lyrics, and downloads the one you keep.",
        "descriptions": {
            "ru": "Делает дубли песни в Suno по её стилю и тексту и скачивает тот, который вы оставили."
        },
        "account": { "service": "Suno" },
        "commands": [
            {
                "key": GENERATE,
                "label": "Make takes in Suno",
                "labels": { "ru": "Сделать дубли в Suno" },
                "description": "Sends the style and the lyrics to Suno: two songs, paid for with your Suno credits.",
                "descriptions": { "ru": "Отправляет стиль и текст в Suno: две песни за ваши кредиты Suno." },
                "target": "work",
                "batch": true,
                "timeout": ALLOWANCE,
            },
            {
                "key": GENERATE_TRIAL,
                "label": "Make takes in Suno",
                "labels": { "ru": "Сделать дубли в Suno" },
                "description": "Sends the trial's text to Suno: two songs, paid for with your Suno credits.",
                "descriptions": { "ru": "Отправляет текст пробы в Suno: две песни за ваши кредиты Suno." },
                "target": "trial",
                "timeout": ALLOWANCE,
            },
        ],
        "settings": settings(),
    })
}

fn settings() -> Value {
    json!([
        setting(
            "model",
            "text",
            json!({ "default": "" }),
            ("Model", "Модель"),
            (
                "A model your Suno plan holds: v6, v6-wild, v6.1, v6.1-wild, v6-mini. Empty: your plan's own.",
                "Модель из вашего тарифа Suno: v6, v6-wild, v6.1, v6.1-wild, v6-mini. Пусто - та, что у тарифа по умолчанию."
            )
        ),
        setting(
            "max_mode",
            "boolean",
            json!({ "default": false }),
            ("Max Mode", "Max Mode"),
            (
                "Keeps a long song consistent, for a multiple of the credits.",
                "Держит длинную песню ровной, но стоит в несколько раз больше кредитов."
            )
        ),
        setting(
            "instrumental",
            "choice",
            json!({
                "default": "auto",
                "options": [
                    { "value": "auto", "label": "When there are no lyrics", "labels": { "ru": "Когда нет текста" } },
                    { "value": "always", "label": "Always", "labels": { "ru": "Всегда" } },
                    { "value": "never", "label": "Never", "labels": { "ru": "Никогда" } },
                ],
            }),
            ("Instrumental", "Инструментал"),
            (
                "A song made as an instrumental has no voice, and its lyrics are not sent.",
                "В инструментале нет голоса, и текст в Suno не отправляется."
            )
        ),
        setting(
            "voice",
            "choice",
            json!({
                "default": "any",
                "options": [
                    { "value": "any", "label": "As the style says", "labels": { "ru": "Как сказано в стиле" } },
                    { "value": "female", "label": "Female", "labels": { "ru": "Женский" } },
                    { "value": "male", "label": "Male", "labels": { "ru": "Мужской" } },
                ],
            }),
            ("Voice", "Голос"),
            (
                "Holds the voice to one gender, whatever the style says.",
                "Держит голос мужским или женским, что бы ни говорил стиль."
            )
        ),
        setting(
            "weirdness",
            "number",
            json!({ "min": 0, "max": 100, "step": 1 }),
            ("Weirdness, %", "Weirdness, %"),
            (
                "How far a song may go from the expected. Empty: Suno's own.",
                "Насколько песня может уйти от ожидаемого. Пусто - как у Suno."
            )
        ),
        setting(
            "style_influence",
            "number",
            json!({ "min": 0, "max": 100, "step": 1 }),
            ("Style influence, %", "Style Influence, %"),
            (
                "How closely the style is followed. Empty: Suno's own.",
                "Насколько строго соблюдается стиль. Пусто - как у Suno."
            )
        ),
        setting(
            "variety",
            "choice",
            json!({
                "default": "own",
                "options": [
                    { "value": "own", "label": "Suno's own", "labels": { "ru": "Как у Suno" } },
                    { "value": "0", "label": "Off", "labels": { "ru": "Выключено" } },
                    { "value": "1", "label": "Normal" },
                    { "value": "2", "label": "High" },
                    { "value": "3", "label": "Extra" },
                    { "value": "4", "label": "Max" },
                ],
            }),
            ("Variety", "Variety"),
            (
                "How freely Suno rewrites the style before it makes the song.",
                "Насколько вольно Suno переписывает стиль, прежде чем делать песню."
            )
        ),
        setting(
            "negative_style",
            "text",
            json!({ "default": "" }),
            ("Steer away from", "Чего избегать"),
            (
                "Styles and instruments no song should have, comma-separated.",
                "Стили и инструменты, которых в песнях быть не должно, через запятую."
            )
        ),
        setting(
            "workspace",
            "text",
            json!({ "default": "" }),
            ("Suno workspace", "Папка в Suno"),
            (
                "The Suno workspace new songs are filed in; one that is not there is made. Empty: none.",
                "Workspace в Suno, куда складываются новые песни; если его нет, он создаётся. Пусто - ни в какой."
            )
        ),
        setting(
            "format",
            "choice",
            json!({
                "default": "mp3",
                "options": [
                    { "value": "mp3", "label": "MP3" },
                    { "value": "wav", "label": "WAV" },
                ],
            }),
            ("Download as", "Скачивать как"),
            (
                "The file a kept take is downloaded as. WAV needs a Suno plan that has it.",
                "В каком виде скачивается оставленный дубль. Для WAV нужен тариф Suno, где он есть."
            )
        ),
        setting(
            "style_roles",
            "text",
            json!({ "default": "style, suno_prompt" }),
            ("Style role", "Роль стиля"),
            (
                "The role of the version that holds the style prompt. Several, comma-separated: the first with a text is sent.",
                "Роль версии с промптом стиля. Можно несколько через запятую: отправляется первая, где есть текст."
            )
        ),
        setting(
            "lyrics_roles",
            "text",
            json!({ "default": "lyrics" }),
            ("Lyrics role", "Роль текста"),
            (
                "The role of the version that holds the lyrics.",
                "Роль версии с текстом песни."
            )
        ),
        setting(
            "duration_field",
            "text",
            json!({ "default": "duration" }),
            ("Length field", "Поле длины"),
            (
                "The work's field that says how long the song should be: 3:45, or seconds. Suno aims at it, 6 minutes at most.",
                "Поле работы, где сказано, какой длины должна быть песня: 3:45 или секунды. Suno целится в неё, самое большее - 6 минут."
            )
        ),
    ])
}

fn setting(
    key: &str,
    kind: &str,
    shape: Value,
    (label, label_ru): (&str, &str),
    (description, description_ru): (&str, &str),
) -> Value {
    let mut whole = json!({
        "key": key,
        "type": kind,
        "label": label,
        "labels": { "ru": label_ru },
        "description": description,
        "descriptions": { "ru": description_ru },
    });
    if let (Some(whole), Value::Object(shape)) = (whole.as_object_mut(), shape) {
        whole.extend(shape);
    }
    whole
}

/// The plugin's own folders on this machine, as kilna hands them.
#[derive(Debug, Clone, Deserialize)]
pub struct Folders {
    /// What holds over every space: the sign-in, the songs ordered.
    pub machine: PathBuf,
}

/// One call, as kilna hands it.
#[derive(Debug, Deserialize)]
pub struct Invocation {
    pub command: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub subject: Value,
    #[serde(default)]
    pub settings: Map<String, Value>,
    #[serde(default)]
    pub folders: Option<Folders>,
    /// The take being kept, as this plugin named it: fetch it, make nothing.
    #[serde(default)]
    pub fetch: Option<Value>,
    /// The base of the window's language tag: `en`, `ru`.
    #[serde(default)]
    pub language: Option<String>,
}

impl Invocation {
    /// A setting as text: empty when it is not set.
    pub fn text(&self, key: &str) -> &str {
        self.settings
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
    }

    pub fn flag(&self, key: &str) -> bool {
        self.settings.get(key).and_then(Value::as_bool) == Some(true)
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        self.settings.get(key).and_then(Value::as_f64)
    }
}

/// What a run spent of the account's credits or downloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quota {
    pub used: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    pub unit: String,
}

/// One song, as kilna keeps it until the person decides.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub url: String,
    pub fetch: Value,
    pub cost: Quota,
    pub meta: Map<String, Value>,
}

/// What the plugin answers.
#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Candidate>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota: Option<Quota>,
}

impl Outcome {
    pub fn failed(message: String) -> Self {
        Self {
            error: Some(message),
            ..Self::default()
        }
    }
}

/// Say what a run is doing, on stderr, as kilna reads it.
pub fn progress(message: &str) {
    let line = json!({ "message": message });
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{line}");
    let _ = err.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_names_the_account_and_a_button_for_a_work_and_a_trial() {
        let manifest = manifest();
        assert_eq!(manifest["account"]["service"], "Suno");
        let targets: Vec<&str> = manifest["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one["target"].as_str().unwrap())
            .collect();
        assert_eq!(targets, ["work", "trial"]);
    }

    /// kilna refuses a manifest at odds with itself: a key named twice, a
    /// default that is none of its options.
    #[test]
    fn every_setting_is_one_kilna_can_draw() {
        let settings = settings();
        let mut keys = std::collections::BTreeSet::new();
        for one in settings.as_array().unwrap() {
            let key = one["key"].as_str().unwrap();
            assert!(keys.insert(key.to_owned()), "{key} is named twice");
            assert!(one["labels"]["ru"].is_string(), "{key} speaks Russian");
            if one["type"] == "choice" {
                let options = one["options"].as_array().unwrap();
                assert!(
                    options
                        .iter()
                        .any(|option| option["value"] == one["default"]),
                    "{key}'s default is one of its options"
                );
            }
        }
    }

    #[test]
    fn a_call_reads_its_settings_and_its_folders() {
        let call: Invocation = serde_json::from_value(json!({
            "command": "generate", "target": "work", "subject": {},
            "settings": { "model": " v6 ", "max_mode": true, "weirdness": 65 },
            "folders": { "machine": "C:/m", "space": "C:/m/spaces/a" },
        }))
        .unwrap();
        assert_eq!(call.text("model"), "v6");
        assert_eq!(call.text("workspace"), "");
        assert!(call.flag("max_mode"));
        assert_eq!(call.number("weirdness"), Some(65.0));
        assert_eq!(call.folders.unwrap().machine, PathBuf::from("C:/m"));
    }
}
