//! Making the songs, and bringing home the one that is kept.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::auth::{self, Session};
use crate::mcp::Suno;
use crate::order::{Order, arguments};
use crate::protocol::{Candidate, Folders, GENERATE, GENERATE_TRIAL, Invocation, Outcome, Quota};
use crate::web::{Failure, Transport};
use crate::words::Words;

/// What a run reaches the world through.
pub struct World<'a> {
    pub transport: &'a mut dyn Transport,
    pub pause: &'a dyn Fn(Duration),
    pub open: &'a dyn Fn(&str) -> Result<(), String>,
    pub tell: &'a dyn Fn(&str),
    /// Now, in seconds since 1970.
    pub now: i64,
}

const CREDITS: &str = "credits";
const DOWNLOADS: &str = "downloads";

/// How many times the songs are waited for, about fifty seconds each: within
/// the twenty-five minutes the manifest asks for.
const WAITS: u32 = 24;
/// How many times a file being prepared is asked for again.
const PREPARES: u32 = 12;

pub fn run(call: &Invocation, world: &mut World<'_>) -> Outcome {
    let words = Words::of(call.language.as_deref());
    let Some(folders) = &call.folders else {
        return Outcome::failed(words.no_folders());
    };
    let done = match (call.target.as_deref(), call.command.as_str()) {
        (Some("account"), "sign_in") => sign_in(folders, world, words),
        (Some("account"), "check") => check(folders, world, words),
        (Some("work"), GENERATE) | (Some("trial"), GENERATE_TRIAL) => match &call.fetch {
            Some(fetch) => bring(call, fetch, folders, world, words),
            None => make(call, folders, world, words),
        },
        _ => Err(Failure::Local(words.unknown(&call.command))),
    };
    done.unwrap_or_else(|failure| Outcome::failed(words.failed(&failure)))
}

fn sign_in(folders: &Folders, world: &mut World<'_>, words: Words) -> Result<Outcome, Failure> {
    (world.tell)(&words.opening_browser());
    let within = Duration::from_secs(9 * 60);
    let token = auth::sign_in(world.transport, words, world.open, within)?;
    token
        .save(&folders.machine)
        .map_err(|cause| Failure::Local(cause.to_string()))?;
    check(folders, world, words)
}

fn check(folders: &Folders, world: &mut World<'_>, words: Words) -> Result<Outcome, Failure> {
    let session = match Session::of(&folders.machine) {
        Ok(session) => session,
        // No account in the answer says it: kilna words it.
        Err(_) => return Ok(Outcome::default()),
    };
    let mut suno = Suno::new(world.transport, session, world.pause);
    let me = suno.call("account-me", &json!({}))?;
    let name = me["display_name"].as_str().unwrap_or_default();
    let handle = me["handle"].as_str().unwrap_or_default();
    let account = match (name, handle) {
        ("", handle) => format!("@{handle}"),
        (name, "") => name.to_owned(),
        (name, handle) => format!("{name} (@{handle})"),
    };
    let held = Balance::read(&mut suno)?;
    Ok(Outcome {
        account: Some(account),
        message: held
            .credits
            .map(|credits| words.balance(credits, held.downloads)),
        quota: held.credits.map(|_| held.quota(0)),
        ..Outcome::default()
    })
}

/// What the account holds now.
#[derive(Debug, Clone, Copy)]
struct Balance {
    credits: Option<u64>,
    month: Option<u64>,
    downloads: Option<u64>,
}

impl Balance {
    fn read(suno: &mut Suno<'_>) -> Result<Self, Failure> {
        let usage = suno.call("account-usage", &json!({}))?;
        let held = &usage["suno_account"];
        Ok(Self {
            credits: held["credits_remaining"].as_u64(),
            month: held["monthly_limit"].as_u64().filter(|limit| *limit > 0),
            downloads: held["download_credits_remaining"].as_u64(),
        })
    }

    fn quota(self, used: u64) -> Quota {
        Quota {
            used,
            left: self.credits,
            limit: self.month,
            unit: CREDITS.to_owned(),
        }
    }
}

/// Which work, or which trial, a call is about.
fn subject(call: &Invocation) -> String {
    let id = |one: &Value| one["id"].as_str().unwrap_or_default().to_owned();
    format!("{}/{}", id(&call.subject), id(&call.subject["trial"]))
}

fn make(
    call: &Invocation,
    folders: &Folders,
    world: &mut World<'_>,
    words: Words,
) -> Result<Outcome, Failure> {
    let asked = arguments(call, words)?;
    let session = Session::of(&folders.machine)?;
    let workspace = call.text("workspace");
    let mut order = Order::of(
        &folders.machine,
        &subject(call),
        &asked,
        workspace,
        world.now,
    )?;
    let tell = world.tell;
    let mut suno = Suno::new(world.transport, session, world.pause);

    if order.clips.is_empty() {
        tell(&words.sending());
        send(&mut suno, &mut order, asked, workspace, folders)?;
    } else {
        tell(&words.picking_up());
    }
    tell(&words.making(order.clips.len()));
    let Some(clips) = wait(&mut suno, &order.clips)? else {
        return Err(Failure::Local(words.still_making()));
    };
    order.close();
    Ok(offer(&clips, &order, words))
}

/// Send an order. One at a time on this machine: a batch runs several of
/// these at once, and each would make the same workspace, or count what
/// another spent as its own.
fn send(
    suno: &mut Suno<'_>,
    order: &mut Order,
    mut asked: Map<String, Value>,
    workspace: &str,
    folders: &Folders,
) -> Result<(), Failure> {
    let _alone = auth::hold(&folders.machine, "sending.lock")?;
    if !workspace.is_empty() {
        asked.insert("workspace_id".into(), json!(filed_in(suno, workspace)?));
    }
    asked.insert("idempotency_key".into(), json!(order.key));
    let before = Balance::read(suno)?;
    order.keep()?;
    let made = match suno.call("audio-create", &Value::Object(asked)) {
        Ok(made) => made,
        Err(failure) => {
            // Suno said no, so there is nothing to pick up. No answer is no
            // such word: the songs may be on their way.
            if matches!(failure, Failure::Refused { .. }) {
                order.close();
            }
            return Err(failure);
        }
    };
    order.clips = made["clip_ids"]
        .as_array()
        .map(|all| all.iter().filter_map(Value::as_str).collect())
        .filter(|all: &Vec<&str>| !all.is_empty())
        .or_else(|| made["id"].as_str().map(|id| vec![id]))
        .ok_or_else(|| Failure::Network("no song was named".into()))?
        .into_iter()
        .map(str::to_owned)
        .collect();
    order.keep()?;
    // The songs are ordered: not knowing what they cost is no reason to stop.
    if let Ok(after) = Balance::read(suno)
        && let (Some(had), Some(has)) = (before.credits, after.credits)
    {
        order.spent = Some(after.quota(had.saturating_sub(has)));
        order.keep()?;
    }
    Ok(())
}

/// The workspace called `name`, made when there is none.
fn filed_in(suno: &mut Suno<'_>, name: &str) -> Result<String, Failure> {
    let mut cursor: Option<String> = None;
    loop {
        let mut asked = json!({ "query": name });
        if let Some(cursor) = &cursor {
            asked["cursor"] = json!(cursor);
        }
        let page = suno.call("workspaces-list", &asked)?;
        let found = page["workspaces"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|one| one["name"].as_str().map(str::trim) == Some(name))
            .and_then(|one| one["id"].as_str());
        if let Some(id) = found {
            return Ok(id.to_owned());
        }
        let next = page["next_cursor"].as_str().filter(|next| !next.is_empty());
        if next.is_none() || next == cursor.as_deref() {
            break;
        }
        cursor = next.map(str::to_owned);
    }
    // Made once: an answer that never came is looked for on the next run.
    let made = suno.once("workspaces-create", &json!({ "name": name }))?;
    made["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Failure::Network("no workspace was named".into()))
}

/// Wait until every song is finished or has failed; `None` when some are
/// still being made after all the waiting a run has.
fn wait(suno: &mut Suno<'_>, ids: &[String]) -> Result<Option<Vec<Value>>, Failure> {
    for turn in 0..WAITS {
        if turn > 0 {
            suno.pause(Duration::from_secs(2));
        }
        let said = suno.call("audio-wait", &json!({ "ids": ids, "until": "complete" }))?;
        let clips = match said["clips"].as_array() {
            Some(clips) => clips.clone(),
            None => vec![said],
        };
        let settled = |clip: &Value| {
            matches!(clip["status"].as_str(), Some("complete" | "error"))
                || (clip["status"].is_null() && !clip["error"].is_null())
        };
        if clips.len() >= ids.len() && clips.iter().all(settled) {
            return Ok(Some(clips));
        }
    }
    Ok(None)
}

/// Why a song did not come out, in Suno's words.
fn why(clip: &Value, words: Words) -> String {
    let error = &clip["error"];
    error
        .as_str()
        .or_else(|| error["message"].as_str())
        .or_else(|| clip["error_message"].as_str())
        .map_or_else(
            || words.no_reason(),
            |why| why.trim_end_matches('.').to_owned(),
        )
}

fn offer(clips: &[Value], order: &Order, words: Words) -> Outcome {
    let (made, failed): (Vec<&Value>, Vec<&Value>) = clips
        .iter()
        .partition(|clip| clip["status"].as_str() == Some("complete"));
    let candidates: Vec<Candidate> = made
        .iter()
        .filter_map(|clip| clip["id"].as_str().map(|id| (clip, id)))
        .enumerate()
        .map(|(at, (clip, id))| Candidate {
            label: words.take(at + 1),
            seconds: clip["metadata"]["duration"].as_f64(),
            note: clip["moderation_warning"].as_str().map(str::to_owned),
            url: clip["song_url"]
                .as_str()
                .map_or_else(|| format!("https://suno.com/song/{id}"), str::to_owned),
            fetch: json!({ "clip": id }),
            cost: Quota {
                used: 1,
                left: None,
                limit: None,
                unit: DOWNLOADS.to_owned(),
            },
            meta: Map::from_iter([("suno_clip".to_owned(), json!(id))]),
        })
        .collect();
    if candidates.is_empty() {
        let reason = failed
            .first()
            .map_or_else(|| words.no_reason(), |clip| why(clip, words));
        return Outcome {
            quota: order.spent.clone(),
            ..Outcome::failed(words.none_came_out(&reason))
        };
    }
    let spent = order.spent.as_ref().map(|spent| spent.used);
    let mut message = words.made(candidates.len(), spent.filter(|spent| *spent > 0));
    if let Some(clip) = failed.first() {
        message = format!("{message} {}", words.one_failed(&why(clip, words)));
    }
    Outcome {
        message: Some(message),
        candidates,
        quota: order.spent.clone(),
        ..Outcome::default()
    }
}

/// Download the kept song into the plugin's folder, where kilna takes it from.
fn bring(
    call: &Invocation,
    fetch: &Value,
    folders: &Folders,
    world: &mut World<'_>,
    words: Words,
) -> Result<Outcome, Failure> {
    let clip = fetch["clip"]
        .as_str()
        .filter(|clip| {
            !clip.is_empty() && clip.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        .ok_or_else(|| Failure::Local(words.no_clip()))?;
    let format = match call.text("format") {
        "wav" => "wav",
        _ => "mp3",
    };
    let folder = folders.machine.join("songs");
    let file = folder.join(format!("{clip}.{format}"));
    let answer = |quota: Option<Quota>| Outcome {
        files: vec![file.display().to_string()],
        quota,
        ..Outcome::default()
    };
    // Downloaded before, and still here: kilna did not take it that time.
    if file.is_file() {
        return Ok(answer(None));
    }

    let tell = world.tell;
    let session = Session::of(&folders.machine)?;
    let mut suno = Suno::new(world.transport, session, world.pause);
    let (url, spent) = address(&mut suno, clip, format, tell, words)?;
    tell(&words.downloading());
    let bytes = suno.file(&url)?;
    if bytes.is_empty() {
        return Err(Failure::Network("an empty file".into()));
    }
    let said = |cause: std::io::Error| Failure::Local(cause.to_string());
    std::fs::create_dir_all(&folder).map_err(said)?;
    let landing = folder.join(format!("{clip}.{format}.part"));
    std::fs::write(&landing, bytes).map_err(said)?;
    std::fs::rename(&landing, &file).map_err(said)?;
    Ok(answer(spent))
}

/// Where Suno serves the song, and what it took to unlock it.
///
/// A song that was unlocked before costs nothing again. One that was not costs
/// one download, which the person agreed to by the button they pressed - it
/// says so - and only when the account has one.
fn address(
    suno: &mut Suno<'_>,
    clip: &str,
    format: &str,
    tell: &dyn Fn(&str),
    words: Words,
) -> Result<(String, Option<Quota>), Failure> {
    let mut spent = None;
    for turn in 0..PREPARES {
        if turn > 0 {
            suno.pause(Duration::from_secs(2));
        }
        let said = suno.call(
            "audio-download",
            &json!({ "id": clip, "format": format, "confirm": spent.is_some() }),
        )?;
        match said["status"].as_str() {
            Some("ok") => {
                let url = said["url"]
                    .as_str()
                    .ok_or_else(|| Failure::Network("no address for the file".into()))?;
                return Ok((url.to_owned(), spent));
            }
            Some("requires_credit") if spent.is_none() => {
                let left = said["credits_remaining"].as_u64();
                if left == Some(0) {
                    return Err(Failure::Local(words.no_downloads()));
                }
                spent = Some(Quota {
                    used: 1,
                    left: left.map(|left| left - 1),
                    limit: None,
                    unit: DOWNLOADS.to_owned(),
                });
            }
            _ => tell(&words.preparing()),
        }
    }
    Err(Failure::Local(words.still_preparing()))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::auth::{RESOURCE, Token};
    use crate::web::{Payload, Request, Response};

    /// Suno, as far as this plugin knows it: each tool answers what the test
    /// queued for it, the last answer again and again.
    #[derive(Default)]
    struct Stage {
        answers: Vec<(&'static str, Vec<Value>)>,
        asked: Vec<(String, Value)>,
        file: Vec<u8>,
        fetched: Vec<Request>,
    }

    impl Stage {
        fn on(mut self, tool: &'static str, answers: Vec<Value>) -> Self {
            self.answers.push((tool, answers));
            self
        }

        fn credits(self, left: &[u64]) -> Self {
            let said = left
                .iter()
                .map(|left| {
                    json!({ "suno_account": {
                        "credits_remaining": left, "monthly_limit": 10000,
                        "download_credits_remaining": 4,
                    } })
                })
                .collect();
            self.on("account-usage", said)
        }

        fn asked_of(&self, tool: &str) -> Vec<&Value> {
            self.asked
                .iter()
                .filter(|(name, _)| name == tool)
                .map(|(_, arguments)| arguments)
                .collect()
        }
    }

    impl Transport for Stage {
        fn send(&mut self, request: &Request) -> Result<Response, String> {
            let answer = |body: Vec<u8>| Response {
                status: 200,
                headers: vec![("content-type".into(), "application/json".into())],
                body,
            };
            if request.url != RESOURCE {
                self.fetched.push(request.clone());
                return Ok(answer(self.file.clone()));
            }
            let Payload::Json(message) = &request.payload else {
                panic!("a call is JSON");
            };
            if message["method"] != "tools/call" {
                let result = json!({ "jsonrpc": "2.0", "id": message["id"], "result": {} });
                return Ok(answer(result.to_string().into_bytes()));
            }
            let tool = message["params"]["name"].as_str().unwrap().to_owned();
            self.asked
                .push((tool.clone(), message["params"]["arguments"].clone()));
            let (_, queue) = self
                .answers
                .iter_mut()
                .find(|(name, _)| *name == tool)
                .unwrap_or_else(|| panic!("{tool} was not expected"));
            let said = if queue.len() > 1 {
                queue.remove(0)
            } else {
                queue[0].clone()
            };
            if said == json!("silence") {
                return Err("timed out".into());
            }
            let refused = said["code"].is_string();
            let result = json!({
                "jsonrpc": "2.0", "id": message["id"],
                "result": {
                    "isError": refused,
                    "content": [{ "type": "text", "text": said.to_string() }],
                },
            });
            Ok(answer(result.to_string().into_bytes()))
        }
    }

    fn signed_in() -> tempfile::TempDir {
        let machine = tempfile::tempdir().unwrap();
        Token::example().save(machine.path()).unwrap();
        machine
    }

    fn call(machine: &tempfile::TempDir, more: Value) -> Invocation {
        let mut whole = json!({
            "command": "generate", "target": "work",
            "subject": {
                "id": "w1", "title": "Tide", "meta": { "duration": 200 },
                "bodies": { "lyrics": "Salt", "style": "folk" },
            },
            "settings": {
                "style_roles": "style", "lyrics_roles": "lyrics", "duration_field": "duration",
            },
            "folders": { "machine": machine.path() },
        });
        for (key, value) in more.as_object().unwrap() {
            whole[key] = value.clone();
        }
        serde_json::from_value(whole).unwrap()
    }

    fn play(call: &Invocation, stage: &mut Stage) -> Outcome {
        let paused = RefCell::new(0);
        run(
            call,
            &mut World {
                transport: stage,
                pause: &|_| *paused.borrow_mut() += 1,
                open: &|_| Ok(()),
                tell: &|_| {},
                now: 1_000_000,
            },
        )
    }

    fn clip(id: &str, status: &str) -> Value {
        json!({
            "id": id, "status": status, "error": null,
            "song_url": format!("https://suno.com/song/{id}"),
            "metadata": { "duration": 198.4 },
        })
    }

    #[test]
    fn two_songs_are_made_and_offered_with_what_they_cost() {
        let machine = signed_in();
        let mut stage = Stage::default()
            .credits(&[100, 90])
            .on("audio-create", vec![json!({ "clip_ids": ["a", "b"] })])
            .on(
                "audio-wait",
                vec![
                    json!({ "clips": [clip("a", "streaming"), clip("b", "complete")] }),
                    json!({ "clips": [clip("a", "complete"), clip("b", "complete")] }),
                ],
            );
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert_eq!(outcome.error, None);
        assert_eq!(outcome.message.as_deref(), Some("2 takes for 10 credits."));
        assert_eq!(outcome.candidates.len(), 2);
        let first = &outcome.candidates[0];
        assert_eq!(first.url, "https://suno.com/song/a");
        assert_eq!(first.seconds, Some(198.4));
        assert_eq!(first.fetch, json!({ "clip": "a" }));
        assert_eq!(first.meta["suno_clip"], "a");
        let quota = outcome.quota.unwrap();
        assert_eq!(
            (quota.used, quota.left, quota.limit),
            (10, Some(90), Some(10000))
        );
        assert_eq!(stage.asked_of("audio-wait").len(), 2);
    }

    /// The network goes after the order left: the next run sends the same key
    /// and is given the same songs, and the run after that orders new ones.
    #[test]
    fn a_run_cut_short_is_picked_up_and_not_paid_for_twice() {
        let machine = signed_in();
        let mut stage = Stage::default()
            .credits(&[100])
            .on("audio-create", vec![json!("silence")]);
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert!(outcome.error.unwrap().contains("not paid for twice"));
        let first = stage.asked_of("audio-create")[0]["idempotency_key"].clone();

        let mut stage = Stage::default()
            .credits(&[90])
            .on("audio-create", vec![json!({ "clip_ids": ["a"] })])
            .on("audio-wait", vec![json!("silence")]);
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert!(outcome.error.is_some());
        assert_eq!(stage.asked_of("audio-create")[0]["idempotency_key"], first);

        // The songs are named by now: nothing is ordered, they are collected.
        let mut stage = Stage::default().on(
            "audio-wait",
            vec![json!({ "clips": [clip("a", "complete")] })],
        );
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert_eq!(outcome.candidates.len(), 1);

        let mut stage = Stage::default()
            .credits(&[90, 80])
            .on("audio-create", vec![json!({ "clip_ids": ["c"] })])
            .on(
                "audio-wait",
                vec![json!({ "clips": [clip("c", "complete")] })],
            );
        play(&call(&machine, json!({})), &mut stage);
        assert_ne!(stage.asked_of("audio-create")[0]["idempotency_key"], first);
    }

    #[test]
    fn a_refused_order_is_forgotten() {
        let machine = signed_in();
        let no = json!({ "code": "insufficient_credits", "error": "Not enough credits" });
        let mut stage = Stage::default().credits(&[3]).on("audio-create", vec![no]);
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert!(outcome.error.unwrap().contains("no credits left"));
        assert_eq!(stage.asked_of("audio-create").len(), 1, "asked once");
        let orders = std::fs::read_dir(machine.path().join("orders")).unwrap();
        assert_eq!(orders.count(), 0);
    }

    #[test]
    fn a_song_that_failed_is_said_beside_the_one_that_came_out() {
        let machine = signed_in();
        let mut broken = clip("b", "error");
        broken["error"] = json!("Lyrics were flagged.");
        let mut stage = Stage::default()
            .credits(&[100, 90])
            .on("audio-create", vec![json!({ "clip_ids": ["a", "b"] })])
            .on(
                "audio-wait",
                vec![json!({ "clips": [clip("a", "complete"), broken.clone()] })],
            );
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert_eq!(outcome.candidates.len(), 1);
        assert_eq!(
            outcome.message.as_deref(),
            Some("1 take for 10 credits. One song did not come out: Lyrics were flagged.")
        );

        let mut stage = Stage::default()
            .credits(&[90, 80])
            .on("audio-create", vec![json!({ "clip_ids": ["b"] })])
            .on("audio-wait", vec![json!({ "clips": [broken] })]);
        let outcome = play(&call(&machine, json!({})), &mut stage);
        assert!(outcome.error.unwrap().contains("flagged"));
        assert_eq!(outcome.quota.unwrap().used, 10, "what it spent is counted");
    }

    #[test]
    fn songs_are_filed_in_the_named_workspace_made_when_missing() {
        let machine = signed_in();
        let set = json!({ "settings": { "style_roles": "style", "workspace": "Harbour" } });
        let listed = json!({ "workspaces": [{ "id": "w-9", "name": "Harbour 2" }] });
        let mut stage = Stage::default()
            .credits(&[100, 90])
            .on("workspaces-list", vec![listed])
            .on("workspaces-create", vec![json!({ "id": "w-1" })])
            .on("audio-create", vec![json!({ "clip_ids": ["a"] })])
            .on(
                "audio-wait",
                vec![json!({ "clips": [clip("a", "complete")] })],
            );
        play(&call(&machine, set), &mut stage);
        assert_eq!(
            stage.asked_of("workspaces-create"),
            [&json!({ "name": "Harbour" })]
        );
        assert_eq!(stage.asked_of("audio-create")[0]["workspace_id"], "w-1");
    }

    #[test]
    fn a_kept_song_is_unlocked_once_and_brought_home() {
        let machine = signed_in();
        let kept = json!({ "fetch": { "clip": "a-1" }, "settings": { "format": "wav" } });
        let mut stage = Stage {
            file: b"RIFF".to_vec(),
            ..Stage::default()
        }
        .on(
            "audio-download",
            vec![
                json!({ "status": "requires_credit", "credits_remaining": 22 }),
                json!({ "status": "processing" }),
                json!({ "status": "ok", "url": "https://files.example/a-1.wav" }),
            ],
        );
        let outcome = play(&call(&machine, kept.clone()), &mut stage);
        assert_eq!(outcome.error, None);
        let file = std::path::PathBuf::from(&outcome.files[0]);
        assert_eq!(file.extension().unwrap(), "wav");
        assert_eq!(std::fs::read(&file).unwrap(), b"RIFF");
        let quota = outcome.quota.unwrap();
        assert_eq!((quota.used, quota.left), (1, Some(21)));
        let confirms: Vec<bool> = stage
            .asked_of("audio-download")
            .iter()
            .map(|one| one["confirm"].as_bool().unwrap())
            .collect();
        assert_eq!(confirms, [false, true, true], "asked before it is spent");
        assert!(
            stage.fetched[0]
                .headers
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("authorization")),
            "the sign-in goes to Suno alone"
        );

        // kilna did not take it: it is still here, and is not paid for again.
        let mut stage = Stage::default();
        let outcome = play(&call(&machine, kept), &mut stage);
        assert_eq!(outcome.files.len(), 1);
        assert_eq!(outcome.quota, None);
    }

    #[test]
    fn a_song_is_not_unlocked_with_no_download_left() {
        let machine = signed_in();
        let mut stage = Stage::default().on(
            "audio-download",
            vec![json!({ "status": "requires_credit", "credits_remaining": 0 })],
        );
        let kept = json!({ "fetch": { "clip": "a-1" } });
        let outcome = play(&call(&machine, kept), &mut stage);
        assert!(outcome.error.unwrap().contains("no downloads left"));
        assert_eq!(stage.asked_of("audio-download").len(), 1);
    }

    #[test]
    fn a_take_that_names_a_path_is_no_song() {
        let machine = signed_in();
        let kept = json!({ "fetch": { "clip": "../token" } });
        let outcome = play(&call(&machine, kept), &mut Stage::default());
        assert!(outcome.error.is_some() && outcome.files.is_empty());
    }

    #[test]
    fn a_check_says_who_is_signed_in_and_what_is_left() {
        let machine = signed_in();
        let check = json!({ "command": "check", "target": "account", "subject": {} });
        let mut stage = Stage::default().credits(&[3085]).on(
            "account-me",
            vec![json!({ "display_name": "Ann", "handle": "ann" })],
        );
        let outcome = play(&call(&machine, check.clone()), &mut stage);
        assert_eq!(outcome.account.as_deref(), Some("Ann (@ann)"));
        assert_eq!(
            outcome.message.as_deref(),
            Some("Credits left: 3085; downloads left: 4.")
        );

        let nobody = tempfile::tempdir().unwrap();
        let outcome = play(&call(&nobody, check), &mut Stage::default());
        assert!(outcome.account.is_none() && outcome.error.is_none());
        let outcome = play(&call(&nobody, json!({})), &mut Stage::default());
        assert!(outcome.error.unwrap().contains("Not signed in"));
    }

    #[test]
    fn a_command_it_does_not_have_is_refused() {
        let machine = signed_in();
        let outcome = play(
            &call(&machine, json!({ "command": "sing", "language": "ru" })),
            &mut Stage::default(),
        );
        assert!(outcome.error.unwrap().contains("не знает команды"));
    }
}
