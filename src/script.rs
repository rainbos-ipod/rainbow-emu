//! The script language: one command per line, `#` starts a comment, and
//! every command runs on virtual time.

use crate::board::Width;
use crate::devices::opto::Button;

/// How long `press` holds a button down.
pub const PRESS_US: u64 = 100_000;
/// How often `turn` moves the wheel unless told otherwise.
pub const TURN_EVERY_US: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Run for a span of virtual time.
    Wait { us: u64 },
    /// Run for a number of cycles, which is a number of steps while a core runs.
    RunCycles(u64),
    /// Hold a button down for `us`, then release it.
    Press { button: Button, us: u64 },
    /// Turn the wheel `positions`, `per_event` of them every `every_us`;
    /// positive is clockwise.
    Turn { positions: i32, per_event: u32, every_us: u64 },
    /// Press or release a button and leave it so, for holding several at once
    /// or through a reset.
    Button { button: Button, down: bool },
    HoldSwitch(bool),
    /// Plug the player into a computer's USB port, or unplug it.
    Usb(bool),
    /// Run until either core executes at this address, after its memory
    /// controller: 0xd31b4 and 0x100d31b4 are the same place.
    RunUntil(u32),
    /// Save the LCD as a PNG in the output directory.
    Screenshot(String),
    /// Start keeping what the I2S output plays, for a WAV in the output
    /// directory, and with `headphone` a second WAV of what the headphones
    /// got, scaled by the codec's headphone gain.
    Record { name: String, headphone: Option<String> },
    /// Write the recording and stop keeping samples.
    RecordStop,
    /// Write every codec register write since reset to a file in the output
    /// directory.
    CodecLog(String),
    /// Name a memory location.
    ProbeDefine { name: String, addr: u32, width: Width },
    /// Record a probe's value in the log now.
    Probe(String),
    /// Record a probe's value every time an address executes from here on.
    ProbeAt { addr: u32, name: String },
    Log(String),
    /// Queue raw bytes for the 3G's dock serial port to receive.
    Serial(Vec<u8>),
    /// Queue one Apple accessory protocol packet for the 3G's dock serial
    /// port: the bytes given are mode, command and parameters, and the
    /// 0xff 0x55 header, length and checksum are added.
    Iap(Vec<u8>),
    /// Log the bytes the 3G sent on its dock serial port since the last
    /// `serial-log`.
    SerialLog,
    /// Stop and wait for GDB on this TCP port; the script goes on when GDB
    /// detaches.
    Gdb(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub line: usize,
    pub cmd: Command,
}

pub fn parse(text: &str) -> Result<Vec<Line>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let src = raw.split('#').next().unwrap().trim();
        if src.is_empty() {
            continue;
        }
        let cmd = parse_line(src).map_err(|e| format!("line {}: {e}", i + 1))?;
        out.push(Line { line: i + 1, cmd });
    }
    Ok(out)
}

fn parse_line(src: &str) -> Result<Command, String> {
    let (word, rest) = src.split_once(char::is_whitespace).unwrap_or((src, ""));
    let rest = rest.trim();
    let args: Vec<&str> = rest.split_whitespace().collect();
    let need = |n: usize| {
        if args.len() == n {
            Ok(())
        } else {
            Err(format!("`{word}` needs {n} argument{}", if n == 1 { "" } else { "s" }))
        }
    };
    Ok(match word {
        "wait" => {
            need(1)?;
            Command::Wait { us: duration(args[0])? }
        }
        "run-cycles" => {
            need(1)?;
            Command::RunCycles(number(args[0])?)
        }
        "press" => {
            need(1)?;
            Command::Press { button: button(args[0])?, us: PRESS_US }
        }
        "hold" => {
            need(2)?;
            Command::Press { button: button(args[0])?, us: duration(args[1])? }
        }
        "down" | "up" => {
            need(1)?;
            Command::Button { button: button(args[0])?, down: word == "down" }
        }
        "turn" => {
            if args.is_empty() || args.len() > 3 {
                return Err("`turn` needs 1 to 3 arguments".into());
            }
            let positions = args[0].parse().map_err(|_| format!("not a number: {}", args[0]))?;
            let per_event = match args.get(1) {
                Some(a) => a.parse().ok().filter(|&n| n > 0).ok_or(format!("not a count of positions: {a}"))?,
                None => 1,
            };
            let every_us = match args.get(2) {
                Some(a) => duration(a)?,
                None => TURN_EVERY_US,
            };
            Command::Turn { positions, per_event, every_us }
        }
        "hold-switch" => {
            need(1)?;
            Command::HoldSwitch(match args[0] {
                "on" => true,
                "off" => false,
                other => return Err(format!("`hold-switch` takes on or off, not `{other}`")),
            })
        }
        "usb" => {
            need(1)?;
            Command::Usb(match args[0] {
                "plug" => true,
                "unplug" => false,
                other => return Err(format!("`usb` takes plug or unplug, not `{other}`")),
            })
        }
        "run-until" => {
            need(1)?;
            Command::RunUntil(address(args[0])?)
        }
        "screenshot" => {
            need(1)?;
            Command::Screenshot(out_file("a screenshot", args[0])?)
        }
        "record" => {
            if !(1..=2).contains(&args.len()) {
                return Err("`record` needs 1 or 2 arguments".into());
            }
            let headphone = args.get(1).map(|a| out_file("a recording", a)).transpose()?;
            Command::Record { name: out_file("a recording", args[0])?, headphone }
        }
        "codec-log" => {
            need(1)?;
            Command::CodecLog(out_file("a codec log", args[0])?)
        }
        "record-stop" => {
            need(0)?;
            Command::RecordStop
        }
        "probe-define" => {
            need(3)?;
            let width = match args[2] {
                "w8" => Width::W8,
                "w16" => Width::W16,
                "w32" => Width::W32,
                other => return Err(format!("a probe width is w8, w16 or w32, not `{other}`")),
            };
            Command::ProbeDefine { name: args[0].into(), addr: address(args[1])?, width }
        }
        "probe" => {
            need(1)?;
            Command::Probe(args[0].into())
        }
        "probe-at" => {
            need(2)?;
            Command::ProbeAt { addr: address(args[0])?, name: args[1].into() }
        }
        "log" => Command::Log(rest.into()),
        "serial" | "iap" => {
            if args.is_empty() {
                return Err(format!("`{word}` needs at least one byte"));
            }
            let bytes = args.iter().map(|a| byte(a)).collect::<Result<Vec<u8>, String>>()?;
            if word == "serial" { Command::Serial(bytes) } else { Command::Iap(iap_packet(&bytes)?) }
        }
        "serial-log" => {
            need(0)?;
            Command::SerialLog
        }
        "gdb" => {
            need(1)?;
            Command::Gdb(args[0].parse().map_err(|_| format!("not a port: {}", args[0]))?)
        }
        other => return Err(format!("unknown command `{other}`")),
    })
}

/// A hex byte, with or without `0x`.
fn byte(s: &str) -> Result<u8, String> {
    u8::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| format!("not a hex byte: {s}"))
}

/// Frames mode, command and parameters as an Apple accessory protocol
/// packet: 0xff 0x55, the length, the bytes and a checksum that makes the
/// length and bytes sum to 0 modulo 256.
pub fn iap_packet(body: &[u8]) -> Result<Vec<u8>, String> {
    if body.len() > 0xff {
        return Err(format!("an iap packet holds at most 255 bytes, not {}", body.len()));
    }
    let mut p = vec![0xff, 0x55, body.len() as u8];
    p.extend(body);
    let sum = p[2..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    p.push(sum.wrapping_neg());
    Ok(p)
}

fn out_file(what: &str, name: &str) -> Result<String, String> {
    if name.contains('/') || name.contains('\\') || name.starts_with('.') {
        return Err(format!("{what} is a file name in the output directory, not `{name}`"));
    }
    Ok(name.into())
}

fn button(s: &str) -> Result<Button, String> {
    Ok(match s {
        "select" => Button::Select,
        "menu" => Button::Menu,
        "play" => Button::Play,
        "next" => Button::Next,
        "previous" => Button::Previous,
        other => return Err(format!("unknown button `{other}`")),
    })
}

fn number(s: &str) -> Result<u64, String> {
    let r = match s.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(&hex.replace('_', ""), 16),
        None => s.replace('_', "").parse(),
    };
    r.map_err(|_| format!("not a number: {s}"))
}

fn address(s: &str) -> Result<u32, String> {
    u32::try_from(number(s)?).map_err(|_| format!("not a 32-bit address: {s}"))
}

fn duration(s: &str) -> Result<u64, String> {
    let (n, scale) = if let Some(n) = s.strip_suffix("us") {
        (n, 1)
    } else if let Some(n) = s.strip_suffix("ms") {
        (n, 1000)
    } else if let Some(n) = s.strip_suffix('s') {
        (n, 1_000_000)
    } else {
        return Err("a duration needs a unit: us, ms or s".into());
    };
    Ok(number(n)? * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_parses_to_its_commands_with_line_numbers() {
        let text = "\
# boot and open Music
wait 10s
press select   # past the Language menu
hold menu 2s
turn -14
turn 96 4 8ms
wait 250ms
run-cycles 1000
hold-switch on
run-until 0x100d31b4
screenshot main.png
probe-define tracks 0x10400000 w16
probe heap
probe-at 0xb6f2c heap
log library loaded
gdb 9001
down menu
up play
record tone.wav
record-stop
usb plug
usb unplug
record song.wav song-hp.wav
codec-log codec.txt
";
        let s = parse(text).unwrap();
        let cmds: Vec<_> = s.iter().map(|l| (l.line, l.cmd.clone())).collect();
        assert_eq!(
            cmds,
            vec![
                (2, Command::Wait { us: 10_000_000 }),
                (3, Command::Press { button: Button::Select, us: 100_000 }),
                (4, Command::Press { button: Button::Menu, us: 2_000_000 }),
                (5, Command::Turn { positions: -14, per_event: 1, every_us: 10_000 }),
                (6, Command::Turn { positions: 96, per_event: 4, every_us: 8_000 }),
                (7, Command::Wait { us: 250_000 }),
                (8, Command::RunCycles(1000)),
                (9, Command::HoldSwitch(true)),
                (10, Command::RunUntil(0x100d_31b4)),
                (11, Command::Screenshot("main.png".into())),
                (12, Command::ProbeDefine { name: "tracks".into(), addr: 0x1040_0000, width: Width::W16 }),
                (13, Command::Probe("heap".into())),
                (14, Command::ProbeAt { addr: 0xb6f2c, name: "heap".into() }),
                (15, Command::Log("library loaded".into())),
                (16, Command::Gdb(9001)),
                (17, Command::Button { button: Button::Menu, down: true }),
                (18, Command::Button { button: Button::Play, down: false }),
                (19, Command::Record { name: "tone.wav".into(), headphone: None }),
                (20, Command::RecordStop),
                (21, Command::Usb(true)),
                (22, Command::Usb(false)),
                (23, Command::Record { name: "song.wav".into(), headphone: Some("song-hp.wav".into()) }),
                (24, Command::CodecLog("codec.txt".into())),
            ]
        );
    }

    #[test]
    fn iap_adds_the_header_length_and_checksum() {
        // Simple remote, play/pause: ff 55 03 02 00 01 fa.
        assert_eq!(parse("iap 02 00 01").unwrap()[0].cmd, Command::Iap(vec![0xff, 0x55, 3, 2, 0, 1, 0xfa]));
        assert_eq!(parse("serial 0xff 55").unwrap()[0].cmd, Command::Serial(vec![0xff, 0x55]));
        assert!(parse("serial zz").is_err());
        assert!(parse("iap").is_err());
    }

    #[test]
    fn errors_name_the_line() {
        assert_eq!(parse("wait 1s\nfly away").unwrap_err(), "line 2: unknown command `fly`");
        assert_eq!(parse("press thumb").unwrap_err(), "line 1: unknown button `thumb`");
        assert_eq!(parse("wait 10").unwrap_err(), "line 1: a duration needs a unit: us, ms or s");
        assert_eq!(parse("turn").unwrap_err(), "line 1: `turn` needs 1 to 3 arguments");
        assert_eq!(parse("turn 8 0").unwrap_err(), "line 1: not a count of positions: 0");
        assert_eq!(parse("record a b c").unwrap_err(), "line 1: `record` needs 1 or 2 arguments");
    }

    #[test]
    fn a_screenshot_name_cannot_leave_the_output_directory() {
        assert!(parse("screenshot ../x.png").is_err());
        assert!(parse("screenshot /tmp/x.png").is_err());
        assert!(parse("record ../x.wav").is_err());
        assert!(parse("record x.wav ../y.wav").is_err());
        assert!(parse("codec-log /tmp/codec.txt").is_err());
    }
}
