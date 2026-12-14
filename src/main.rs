use std::io::BufWriter;
use std::process::ExitCode;

use std::path::Path;

use rainbow_emu::board::{Model, Power, Trace};
use rainbow_emu::devices::ide::DiskKind;
use rainbow_emu::runner::Runner;
use rainbow_emu::system::{Config, Stop, System};

const USAGE: &str = "\
usage: rainbow-emu --firmware <file> [options]

  --firmware <file>      firmware partition image (e.g. Firmware-4.3.1.1)
  --disk <file>          raw disk image, held in memory (default: blank); on the
                         Video an empty firmware partition gets --firmware, and on
                         the 5.5G a disk in 512-byte blocks, such as testlib's, is
                         rebuilt in 2048-byte ones
  --blank-disk-mib <n>   size of the blank disk (default 64); on the Video the blank
                         disk holds the firmware partition and an empty FAT32
                         volume, and is at least 256; on the 3G likewise, in
                         512-byte blocks, at least 128
  --write-back           when the run ends, write the sectors the firmware wrote
                         into the --disk file
  --save-disk <file>     when the run ends, write the whole disk to <file>
  --disk-kind <kind>     what the drive reports in IDENTIFY: hdd (a Toshiba
                         MK2004GAL) or flash (an iFlash adapter) (default hdd)
  --model <model>        the iPod: 4g (the 4G mono), mini2g, color (the 4G Color
                         and Photo), video (the 5.5G), video5g or 3g (default 4g)
  --board <rev>          the board revision: 0x50013 or 0x50014 on the 4G mono
                         (default 0x50014), 0x7xxxx on the mini 2G (default 0x70000),
                         0x6xxxx on the 4G Color (default 0x60000), 0xb0011 and up
                         on the 5.5G (default 0xb0011), below on the 5G (default
                         0xb0005), 0x3xxxx on the 3G (default 0x30001)
  --policy-flags <n>     sysinfo's PolicyFlags word; bit 0 caps the volume as on EU
                         players (default: left as RAM's fill, which has bit 0 set)
  --power <source>       battery, firewire or usb (default battery)
  --cycles-per-us <n>    instructions per virtual microsecond (default 80)
  --steps <n>            stop after n steps (default 300000000; no limit with --script)
  --until <addr>         stop before either core executes at <addr>
  --script <file>        run a script headless; needs --out
  --out <dir>            where a script writes run.log and its screenshots
  --gdb <port>           wait for GDB at reset on 127.0.0.1:<port>; the run ends when it detaches
  --until-screen         stop once the LCD has drawn a screen and gone quiet
  --quiet-steps <n>      steps without LCD writes that count as quiet (default 5000000)
  --trace <file>         write each device access to <file>
  --trace-limit <n>      stop tracing after n device accesses
  --screenshot <file>    write the LCD to <file> as PNG at the end
  --wav <file>           write everything the I2S output played to <file> at the end,
                         as a 16-bit stereo WAV
  --headphone-wav <file> write the same frames to <file> as the headphones got them,
                         scaled by the codec's headphone gain, as a 32-bit float WAV
  --codec-log <file>     write every codec register write to <file> at the end
  --quiet                do not report unimplemented accesses as they happen
";

struct Args {
    firmware: String,
    disk: Option<String>,
    write_back: bool,
    save_disk: Option<String>,
    blank_mib: usize,
    cfg: Config,
    steps: Option<u64>,
    until: Option<u32>,
    script: Option<String>,
    out: Option<String>,
    gdb: Option<u16>,
    until_screen: bool,
    quiet_steps: u64,
    trace: Option<String>,
    trace_limit: u64,
    screenshot: Option<String>,
    wav: Option<String>,
    headphone_wav: Option<String>,
    codec_log: Option<String>,
    quiet: bool,
}

fn parse_num(s: &str) -> Result<u64, String> {
    let r = match s.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => s.replace('_', "").parse(),
    };
    r.map_err(|_| format!("not a number: {s}"))
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        firmware: String::new(),
        disk: None,
        write_back: false,
        save_disk: None,
        blank_mib: 64,
        cfg: Config::default(),
        steps: None,
        until: None,
        script: None,
        out: None,
        gdb: None,
        until_screen: false,
        quiet_steps: 5_000_000,
        trace: None,
        trace_limit: u64::MAX,
        screenshot: None,
        wav: None,
        headphone_wav: None,
        codec_log: None,
        quiet: false,
    };
    let mut model = Model::Mono4g;
    let mut board_rev = None;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = || it.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--firmware" => a.firmware = val()?,
            "--disk" => a.disk = Some(val()?),
            "--write-back" => a.write_back = true,
            "--save-disk" => a.save_disk = Some(val()?),
            "--power" => {
                let v = val()?;
                a.cfg.power = Power::parse(&v).ok_or(format!("unknown power source {v}"))?;
            }
            "--disk-kind" => {
                let v = val()?;
                a.cfg.disk_kind = DiskKind::parse(&v).ok_or(format!("unknown disk kind {v}"))?;
            }
            "--blank-disk-mib" => a.blank_mib = parse_num(&val()?)? as usize,
            "--model" => {
                let v = val()?;
                model = Model::parse(&v).ok_or(format!("unknown model {v}"))?;
            }
            "--board" => board_rev = Some(parse_num(&val()?)? as u32),
            "--policy-flags" => a.cfg.policy_flags = Some(parse_num(&val()?)? as u32),
            "--cycles-per-us" => a.cfg.cycles_per_us = parse_num(&val()?)?.max(1),
            "--steps" => a.steps = Some(parse_num(&val()?)?),
            "--until" => a.until = Some(parse_num(&val()?)? as u32),
            "--script" => a.script = Some(val()?),
            "--out" => a.out = Some(val()?),
            "--gdb" => a.gdb = Some(parse_num(&val()?)? as u16),
            "--until-screen" => a.until_screen = true,
            "--quiet-steps" => a.quiet_steps = parse_num(&val()?)?,
            "--trace" => a.trace = Some(val()?),
            "--trace-limit" => a.trace_limit = parse_num(&val()?)?,
            "--screenshot" => a.screenshot = Some(val()?),
            "--wav" => a.wav = Some(val()?),
            "--headphone-wav" => a.headphone_wav = Some(val()?),
            "--codec-log" => a.codec_log = Some(val()?),
            "--quiet" => a.quiet = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if a.firmware.is_empty() {
        return Err("--firmware is required".into());
    }
    if a.until.is_some() && (a.script.is_some() || a.gdb.is_some()) {
        return Err("--until works without --script and --gdb; a script has run-until".into());
    }
    if a.gdb.is_some() && a.script.is_some() {
        return Err("use a script's `gdb <port>` command instead of --gdb with --script".into());
    }
    if a.script.is_some() != a.out.is_some() {
        return Err("--script and --out go together".into());
    }
    if a.write_back && a.disk.is_none() {
        return Err("--write-back needs --disk".into());
    }
    a.cfg.model = model;
    a.cfg.board_rev = board_rev.unwrap_or(model.default_board_rev());
    if !model.board_rev_ok(a.cfg.board_rev) {
        eprintln!("warning: board revision {:#x} is not a {} revision", a.cfg.board_rev, model.name());
    }
    Ok(a)
}

fn run(a: Args) -> Result<(), String> {
    let firmware = std::fs::read(&a.firmware).map_err(|e| format!("{}: {e}", a.firmware))?;
    if let Some(block) = a.cfg.model.disk_block() {
        let laid_out = rainbow_emu::hle::sector_size(&firmware);
        if laid_out != block {
            eprintln!(
                "warning: {} is laid out for {laid_out}-byte sectors, and the {}'s disk has {block}-byte blocks",
                a.firmware,
                a.cfg.model.name()
            );
        }
    }
    let disk = match &a.disk {
        Some(p) => {
            let disk = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
            match a.cfg.model.disk_block() {
                Some(block) => {
                    let (disk, fitted) =
                        rainbow_emu::disk::for_video(disk, &firmware, block).map_err(|e| format!("{p}: {e}"))?;
                    if fitted == rainbow_emu::disk::Fitted::Rebuilt && a.write_back {
                        let model = a.cfg.model.name();
                        return Err(format!("{p} has 512-byte blocks and the {model} 2048: use --save-disk, not --write-back"));
                    }
                    disk
                }
                None => disk,
            }
        }
        None => match a.cfg.model.disk_block() {
            Some(block) => rainbow_emu::disk::video_blocks(&firmware, a.blank_mib.max(256) << 20, block)?,
            // 2.3 needs a partition table and a FAT32 volume to get to its first screen.
            None if a.cfg.model.pp5002() => rainbow_emu::disk::video_blocks(&firmware, a.blank_mib.max(128) << 20, 512)?,
            None => vec![0; a.blank_mib << 20],
        },
    };
    let mut sys = System::new(&a.cfg, &firmware, disk)?;
    sys.ctx.quiet = a.quiet;
    if a.wav.is_some() || a.headphone_wav.is_some() {
        sys.board.i2s.start_recording();
    }
    if let Some(path) = &a.trace {
        let f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        sys.board.trace = Some(Trace {
            out: Box::new(BufWriter::with_capacity(1 << 20, f)),
            limit: a.trace_limit,
            count: 0,
        });
    }

    let started = std::time::Instant::now();
    let mut failure = None;
    let stop = if let (Some(path), Some(out)) = (&a.script, &a.out) {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let script = rainbow_emu::script::parse(&text).map_err(|e| format!("{path}: {e}"))?;
        std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
        let mut runner = Runner::new(&mut sys, Path::new(out), a.steps.unwrap_or(u64::MAX));
        runner.gdb = Some(Box::new(|sys, port, on_break| rainbow_emu::gdb::serve(sys, port, on_break)));
        match runner.run(&script) {
            Ok(()) => "end of script".to_string(),
            Err(e) => {
                failure = Some(format!("{path}: {e}"));
                "script error".to_string()
            }
        }
    } else if let Some(port) = a.gdb {
        rainbow_emu::gdb::serve(&mut sys, port, &mut |_, _, _| {})?;
        "GDB detached".to_string()
    } else {
        if let Some(addr) = a.until {
            sys.add_breakpoint(addr);
        }
        match sys.run(a.steps.unwrap_or(300_000_000), a.until_screen.then_some(a.quiet_steps)) {
            Stop::Breakpoint { core, pc } => format!("{} reached {pc:#010x}", core.name()),
            other => other.describe().to_string(),
        }
    };
    let elapsed = started.elapsed();

    if let Some(t) = sys.board.trace.as_mut() {
        t.out.flush().map_err(|e| e.to_string())?;
    }
    if a.write_back {
        let path = a.disk.as_deref().unwrap();
        let mut f = std::fs::OpenOptions::new().write(true).open(path).map_err(|e| format!("{path}: {e}"))?;
        let n = sys.board.eide.drive.write_back(&mut f).map_err(|e| format!("{path}: {e}"))?;
        println!("wrote back {n} sectors to {path}");
    }
    if let Some(path) = &a.save_disk {
        std::fs::write(path, &sys.board.eide.drive.image).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = &a.screenshot {
        std::fs::write(path, rainbow_emu::screenshot_png(&sys)).map_err(|e| format!("{path}: {e}"))?;
    }

    if let Some(path) = &a.wav {
        let wav = sys.board.i2s.recording_wav(0).expect("--wav records from reset");
        std::fs::write(path, wav).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = &a.headphone_wav {
        let wav = sys.board.i2s.headphone_wav(0).expect("--headphone-wav records from reset");
        std::fs::write(path, wav).map_err(|e| format!("{path}: {e}"))?;
    }
    if let Some(path) = &a.codec_log {
        std::fs::write(path, sys.board.codec.borrow().log()).map_err(|e| format!("{path}: {e}"))?;
    }

    use rainbow_emu::ctx::Core;
    println!("stopped: {stop}");
    println!(
        "steps: {}  virtual time: {:.3} s  host time: {:.2} s",
        sys.steps,
        sys.ctx.cycles as f64 / sys.ctx.cycles_per_us as f64 / 1e6,
        elapsed.as_secs_f64()
    );
    println!("pc: CPU {:#010x}  COP {:#010x}", sys.pc(Core::Cpu), sys.pc(Core::Cop));
    println!("LCD writes: {}", sys.board.lcd_writes());
    if a.cfg.model.is_video() {
        let c = &sys.board.bcm.counts;
        println!(
            "BCM2722: {} bytes written, {} messages, {} general commands, {} surfaces, {} frames shown, {} commands",
            c.bytes_written, c.messages, c.general_commands, c.surfaces, c.presents, c.commands
        );
    }
    if let Some(t) = &sys.board.trace {
        println!("device accesses: {}", t.count);
    }
    let unimpl: Vec<_> = sys.ctx.unimplemented_accesses().collect();
    if !unimpl.is_empty() {
        println!("unimplemented accesses ({}):", unimpl.len());
        for (dev, off, kind) in unimpl {
            println!("  {kind:?} {dev} +{off:#x}");
        }
    }
    if let Some(f) = failure {
        return Err(f);
    }
    Ok(())
}

use std::io::Write;

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("error: {e}\n");
            }
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
