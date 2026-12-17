//! Event authorization is separate from the ordinary ArrowCloud play upload.
use super::{ARROWCLOUD_API_BASE_URL, network};
use deadlib_serialize::json::{self, Value};
use deadsync_score::hard_tech_arena::{Pass, Set, State};
use std::time::{Duration, Instant};

const BAD: &str = "Unexpected Hard Tech Arena response";
const OFFLINE: &str = "ArrowCloud is offline";
const REGISTER: &str = "Register for Hard Tech Arena and reload your profile";

fn body(key: &str, hash: Option<&str>) -> Result<Value, String> {
    let auth = format!("Bearer {}", key.trim());
    let agent = network::get_agent();
    let base = format!("{ARROWCLOUD_API_BASE_URL}/v1/events/hard-tech-arena");
    let response = if let Some(hash) = hash {
        if hash.len() != 16 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Invalid chart hash".into());
        }
        agent
            .post(&format!("{base}/start"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .http_status_as_error(false)
            .send(format!(r#"{{"chartHash":"{hash}"}}"#).into_bytes())
    } else {
        agent
            .get(&format!("{base}/state"))
            .header("Authorization", &auth)
            .header("Content-Type", "application/json")
            .http_status_as_error(false)
            .call()
    }
    .map_err(|_| OFFLINE)?;
    let status = response.status().as_u16();
    let text = network::read_text_body_bounded(response, 128 * 1024).map_err(|_| BAD)?;
    match status {
        200..=299 => json::from_str(&text).map_err(|_| BAD.into()),
        401 => Err("Invalid ArrowCloud API key".into()),
        403 => Err(REGISTER.into()),
        400 if hash.is_some() => Err("This chart is not part of the event".into()),
        _ => {
            let error = json::from_str(&text).ok();
            let message = error
                .as_ref()
                .and_then(|v| v.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("Event request failed");
            Err(format!("ArrowCloud {status}: {message}"))
        }
    }
}

fn decode_set(value: Option<&Value>) -> Option<Set> {
    let Some(set) = value.filter(|v| !v.is_null()) else {
        return Some(Set::default());
    };
    let score = u32::try_from(set.get("score")?.as_u64()?).ok()?;
    let rows = set.get("passes")?.as_array()?;
    if rows.len() > 5 {
        return None;
    }
    let mut passes = Vec::with_capacity(5);
    for row in rows {
        let hash = row.get("chartHash")?.as_str()?.to_owned();
        let title = row.get("title")?.as_str()?.to_owned();
        let points = u32::try_from(row.get("points")?.as_u64()?).ok()?;
        if points > u32::MAX / 5 {
            return None;
        }
        passes.push(Pass {
            hash,
            title,
            points,
        });
    }
    passes.sort_by_key(|p| std::cmp::Reverse(p.points));
    Some(Set { score, passes })
}

fn decode_state(v: &Value, now: Instant) -> Result<State, String> {
    match v.get("registered").and_then(Value::as_bool) {
        Some(true) => {}
        Some(false) => return Err(REGISTER.into()),
        None => return Err(BAD.into()),
    }
    let deadline = |name| {
        let seconds = v.get(name)?.as_f64()?;
        now.checked_add(Duration::try_from_secs_f64(seconds.max(0.0)).ok()?)
    };
    let mut state = State {
        current: decode_set(v.get("currentSet")).ok_or(BAD)?,
        best: decode_set(v.get("bestSet")).ok_or(BAD)?,
        overall: decode_set(v.get("overall")).ok_or(BAD)?,
        ..State::default()
    };
    match v
        .get("setStatus")
        .and_then(|s| s.get("state"))
        .and_then(Value::as_str)
    {
        Some("ready") => {}
        Some(status @ ("in-progress" | "cooldown")) => {
            state.next = Some(deadline("secondsUntilNextSet").ok_or(BAD)?);
            if status == "in-progress" {
                state.ends = Some(deadline("setSecondsRemaining").ok_or(BAD)?);
                if let Some(date) = v
                    .get("currentSet")
                    .and_then(|s| s.get("startedAt"))
                    .and_then(Value::as_str)
                    .and_then(|s| s.get(..10))
                    .filter(|s| s.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
                {
                    state.start_date = date.to_owned();
                }
            }
        }
        _ => return Err(BAD.into()),
    }
    Ok(state)
}

fn decode_start(v: &Value) -> Result<(), String> {
    match v.get("counts").and_then(Value::as_bool) {
        Some(true) => Ok(()),
        Some(false) => Err(match v.get("reason").and_then(Value::as_str) {
            Some("cooldown") => "Event set is in cooldown",
            Some("outside-event") => "Outside the event window",
            _ => BAD,
        }
        .into()),
        None => Err(BAD.into()),
    }
}

pub fn state(key: &str) -> Result<State, String> {
    decode_state(&body(key, None)?, Instant::now())
}

pub fn start(key: &str, hash: &str) -> Result<(), String> {
    decode_start(&body(key, Some(hash))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_score::hard_tech_arena::Timer;
    #[test]
    fn hard_tech_arena_state_and_start() {
        let now = Instant::now();
        let v=json::from_str(r#"{"registered":true,"setStatus":{"state":"in-progress"},"setSecondsRemaining":120,"secondsUntilNextSet":600,"currentSet":{"score":1234,"startedAt":"2027-01-21T13:00:00Z","passes":[{"chartHash":"82decce07d4995cc","title":"Test","points":1234}]},"bestSet":null}"#).unwrap();
        let s = decode_state(&v, now).unwrap();
        assert_eq!(s.current.passes[0].points, 1234);
        assert_eq!(s.start_date, "2027-01-21");
        assert_eq!(s.timer(now), Timer::Playing(120));
        assert_eq!(
            s.timer(now + Duration::from_secs(121)),
            Timer::Cooldown(479)
        );
        assert_eq!(s.timer(now + Duration::from_secs(600)), Timer::Ready);
        for s in [r#"{"registered":false}"#, r#"{"registered":true}"#, "null"] {
            assert!(decode_state(&json::from_str(s).unwrap(), now).is_err());
        }
        assert!(decode_start(&json::from_str(r#"{"counts":true}"#).unwrap()).is_ok());
        for s in [
            r#"{"counts":false,"reason":"cooldown"}"#,
            r#"{"counts":false,"reason":"outside-event"}"#,
            "{}",
        ] {
            assert!(decode_start(&json::from_str(s).unwrap()).is_err());
        }
    }
}
