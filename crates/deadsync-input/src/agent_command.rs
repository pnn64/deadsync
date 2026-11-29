//! Line protocol for the agent input socket (`DEADSYNC_AGENT_INPUT`).

use deadlib_platform::input::KeyCode;

/// One parsed agent command line.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Press(KeyCode),
    Down(KeyCode),
    Up(KeyCode),
    Screen,
}

/// Parse one command line, or return the reason it is invalid.
pub fn parse_command(line: &str) -> Result<Command, String> {
    let mut words = line.split_whitespace();
    let verb = words.next().ok_or("empty command")?;
    let arg = words.next();
    if words.next().is_some() {
        return Err("too many arguments".into());
    }
    let key = |arg: Option<&str>| {
        let name = arg.ok_or_else(|| format!("{verb} needs a KeyCode"))?;
        crate::bindings::parse_keycode_to_key(&format!("KeyCode::{name}"))
            .ok_or_else(|| format!("unknown KeyCode {name}"))
    };
    match verb {
        "press" => key(arg).map(Command::Press),
        "down" => key(arg).map(Command::Down),
        "up" => key(arg).map(Command::Up),
        "screen" if arg.is_none() => Ok(Command::Screen),
        "screen" => Err("screen takes no arguments".into()),
        _ => Err(format!("unknown command {verb}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands() {
        assert_eq!(
            parse_command("press Enter"),
            Ok(Command::Press(KeyCode::Enter))
        );
        assert_eq!(
            parse_command("down ArrowDown"),
            Ok(Command::Down(KeyCode::ArrowDown))
        );
        assert_eq!(parse_command("up F8\n"), Ok(Command::Up(KeyCode::F8)));
        assert_eq!(parse_command("  screen "), Ok(Command::Screen));
    }

    #[test]
    fn rejects_bad_commands() {
        for bad in [
            "",
            "press",
            "press Nope",
            "press Enter Enter",
            "screen x",
            "jump Enter",
        ] {
            assert!(parse_command(bad).is_err(), "{bad:?} should fail");
        }
    }
}
