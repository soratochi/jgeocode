mod bench;
mod pack;
mod transform;
use jgeocode_core::*;
use serde_json::{Value, json};
use std::{env, fs, path::Path, process::ExitCode};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "jgeocode — オフライン日本住所検索
  pack <input.jagc> <output.jagcp> [--level 3|9|19] [--threads N] [--json]
    compact: JGPK v2 (default level 19), other profiles: JGPK v1 (default level 9)
  unpack <input.jagcp> <output.jagc> [--threads N] [--verify] [--json]
  build [--profile lite|standard|compact] <source-dir> <file.jagc>
  bench [--mode reverse|forward] [--json] [--verify] <file.jagc> [addresses.txt]  (UTF-8、1行1住所、省略時は合成負荷)
  forward [--verify] [--json] <file.jagc> <address>
  attribution [--verify] <file.jagc>
  verify <file.jagc>
  reverse <file.jagc> <lat> <lon> [--max-distance-m m] [--no-coastal-margin] [--strict-radius] [--verify] [--json]
通常の forward と attribution は高速な open() を使用します。
破損検証には jgeocode verify または --verify を指定してください。
-h, --help, help   -V, --version";
fn warnings(w: WarningFlags) -> Vec<&'static str> {
    w.iter_names().map(|(n, _)| n).collect()
}
fn address(a: &ResolvedAddress) -> Value {
    json!({"match_level":format!("{:?}",a.match_level),"address_system":format!("{:?}",a.address_system),
 "pref_code":a.pref_code,"lg_code":format!("{:06}",a.lg_code),"muni_idx":a.muni_idx,"town_idx":a.town_idx,
 "machiaza_id":a.machiaza_id.map(|id|id.to_string()),"block_num":a.block_num,"block_sub":a.block_sub,
 "rsdt_num":a.rsdt_num,"rsdt_sub":a.rsdt_sub,"coord":a.coord.map(|c|json!({"lat_e7":c.lat_e7,"lon_e7":c.lon_e7})),
 "coord_source":format!("{:?}",a.coord_source),"matched_raw":a.matched_raw,"residual":a.residual,"street_prefix":a.street_prefix})
}
fn output(r: &GeocodeResult) -> Value {
    let mut v = match &r.status {
        GeocodeStatus::Resolved(a) => {
            let mut v = address(a);
            v["status"] = json!("Resolved");
            v
        }
        GeocodeStatus::Unresolved(reason) => {
            json!({"status":"Unresolved","reason":format!("{reason:?}")})
        }
        GeocodeStatus::Ambiguous(a) => {
            json!({"status":"Ambiguous","reason":format!("{:?}",a.reason),"total_candidate_count":a.total_candidate_count,
 "candidates":a.candidates.iter().map(|c|{let mut v=address(&c.resolved);v["warnings"]=json!(warnings(c.warnings));v}).collect::<Vec<_>>()})
        }
    };
    v["input_byte_len"] = json!(r.input_byte_len);
    v["warnings"] = json!(warnings(r.warnings));
    v
}
// The Windows cache manager can keep every mapped page resident during a
// sequential checksum. Bound the CLI process only, after all ETL buffers have
// been released. The mapping stays intact; clean pages can be read again.
#[cfg(all(windows, target_pointer_width = "64"))]
fn bound_verification(file: &fs::File, limit: usize) -> Result<()> {
    use std::ffi::c_void;

    const HARD_MAX: u32 = 4;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn SetProcessWorkingSetSizeEx(
            process: *mut c_void,
            min: usize,
            max: usize,
            flags: u32,
        ) -> i32;
    }
    if file.metadata()?.len() > limit as u64 {
        // SAFETY: GetCurrentProcess provides a valid pseudo-handle for this
        // one-shot command. The quota takes sizes by value and no buffers.
        if unsafe { SetProcessWorkingSetSizeEx(GetCurrentProcess(), 1 << 20, limit, HARD_MAX) } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}
// Stage next to the destination so publication is a single rename.
struct Pending(std::path::PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn build_checked(
    path: &Path,
    lite: bool,
    compact: bool,
    out: &Path,
) -> Result<jgeocode_builder::Build> {
    let tmp = out.with_extension(format!("jagc.{}.part", std::process::id()));
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let handle = options.create_new(true).read(true).write(true).open(&tmp)?;
    let pending = Pending(tmp);
    let file = handle;
    use std::io::Write;
    let log_path = out.with_extension(format!("quarantine.{}.part", std::process::id()));
    let log_file = fs::File::create_new(&log_path)?;
    let staged_log = Pending(log_path);
    let mut log = std::io::BufWriter::new(log_file);
    let result = if compact {
        jgeocode_builder::build_compact(path, &file, &mut log)?
    } else {
        jgeocode_builder::build_with_log(path, lite, &file, &mut log)?
    };
    log.flush()?;
    drop(log);
    {
        #[cfg(all(windows, target_pointer_width = "64"))]
        bound_verification(&file, 3 << 30)?;
        // SAFETY: this fresh private file has a single writer. All buffered
        // writes have finished and the mapping is dropped before publication.
        let bytes = unsafe { memmap2::Mmap::map(&file)? };
        Dict::open_verified(&bytes)?;
    }
    drop(file);
    fs::rename(&pending.0, out)?;
    if result.audit["source"].get("files").is_some() {
        fs::rename(&staged_log.0, out.with_file_name("quarantine_coords.jsonl"))?;
    }
    Ok(result)
}
fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let cmd = args.next().ok_or("コマンドを指定してください")?;
    let mut rest: Vec<_> = args.collect();
    let commands = [
        "pack",
        "unpack",
        "bench",
        "build",
        "forward",
        "attribution",
        "verify",
        "reverse",
    ];
    if matches!(cmd.as_str(), "help" | "--help" | "-h")
        || commands.contains(&cmd.as_str())
            && (rest.iter().any(|s| matches!(s.as_str(), "-h" | "--help")) || rest == ["help"])
    {
        println!("{HELP}");
        return Ok(());
    }
    if matches!(cmd.as_str(), "--version" | "-V") || rest == ["--version"] || rest == ["-V"] {
        println!("jgeocode {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let expected = match cmd.as_str() {
        "bench" | "build" | "forward" | "pack" | "unpack" => 2,
        "reverse" => 3,
        "verify" | "attribution" => 1,
        _ => return Err(format!("unknown command {cmd}").into()),
    };
    let mut level = None;
    let mut threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(6);
    let mut verify = cmd == "verify";
    let mut as_json = false;
    let mut options = ReverseOptions::default();
    let mut lite = false;
    let mut compact = false;
    let mut reverse = false;
    let mut args = std::mem::take(&mut rest).into_iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        let mut value = || {
            inline
                .map(str::to_owned)
                .or_else(|| args.next())
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match (cmd.as_str(), flag) {
            ("pack", "--level") => {
                level = Some(match value()?.as_str() {
                    "3" => 3,
                    "9" => 9,
                    "19" => 19,
                    _ => return Err("invalid --level (3, 9, 19)".into()),
                });
            }
            ("pack" | "unpack", "--threads") => {
                threads = value()?
                    .parse()
                    .ok()
                    .filter(|v| (1..=8).contains(v))
                    .ok_or("invalid --threads (1..8)")?;
            }
            ("build", "--profile") => {
                compact = false;
                lite = match value()?.as_str() {
                    "compact" => {
                        compact = true;
                        true
                    }
                    "lite" => true,
                    "standard" => false,
                    v => return Err(format!("invalid --profile {v}").into()),
                }
            }
            ("bench", "--mode") => {
                reverse = match value()?.as_str() {
                    "reverse" => true,
                    "forward" => false,
                    v => return Err(format!("invalid --mode {v}").into()),
                }
            }
            ("reverse", "--max-distance-m") => {
                options.max_distance_m = value()?.parse().map_err(|_| "invalid --max-distance-m")?
            }
            ("reverse", "--no-coastal-margin") if inline.is_none() => {
                options.allow_coastal_margin = false
            }
            ("reverse", "--strict-radius") if inline.is_none() => {
                options.allow_municipality_only = false
            }
            ("pack" | "unpack" | "reverse" | "forward" | "bench", "--json") if inline.is_none() => {
                as_json = true
            }
            ("unpack" | "reverse" | "forward" | "bench" | "attribution", "--verify")
                if inline.is_none() =>
            {
                verify = true
            }
            (_, "--") => {
                rest.extend(args);
                break;
            }
            _ if arg.starts_with('-') && arg.parse::<f64>().is_err() => {
                return Err(format!("unknown option {arg}").into());
            }
            _ => rest.push(arg),
        }
    }
    if rest.len() != expected && !(cmd == "bench" && rest.len() == 1) {
        return Err(format!("{cmd}: invalid argument count {}", rest.len()).into());
    }
    let path = Path::new(&rest[0]);
    if matches!(cmd.as_str(), "pack" | "unpack") {
        return pack::run(
            path,
            Path::new(&rest[1]),
            if cmd == "pack" {
                pack::Mode::Pack(level)
            } else {
                pack::Mode::Unpack
            },
            threads,
            verify,
            as_json,
        );
    }
    if cmd == "build" {
        let out = Path::new(&rest[1]);
        if out.extension().and_then(|x| x.to_str()) != Some("jagc") {
            return Err("出力には .jagc ファイルを指定してください".into());
        }
        if !path.join("source.json").is_file() {
            return Err("入力ディレクトリに source.json がありません".into());
        }
        if let Some(parent) = out
            .parent()
            .filter(|p| !p.as_os_str().is_empty() && !p.is_dir())
        {
            return Err(format!(
                "出力先 {} の親ディレクトリ {} が存在しません",
                out.display(),
                parent.display()
            )
            .into());
        }
        let mut result = build_checked(path, lite, compact, out)?;
        result.audit["smoke"] = json!({"verified":true});
        fs::write(
            out.with_file_name("build_audit.json"),
            serde_json::to_vec_pretty(&result.audit)?,
        )?;
        println!("{} ({} bytes)", out.display(), result.audit["total_bytes"]);
        return Ok(());
    }
    if path.is_dir() {
        return Err("ディレクトリではなく辞書ファイルを指定してください".into());
    }
    let read_error =
        |e: std::io::Error| format!("辞書 {} を読み込めません ({})", path.display(), e.kind());
    #[cfg(all(windows, target_pointer_width = "64"))]
    let bytes = {
        use std::os::windows::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .map_err(read_error)?;
        if file.metadata()?.len() == 0 {
            return Err("empty dictionary".into());
        }
        if verify {
            bound_verification(&file, 3 << 30)?;
        }
        // SAFETY: FILE_SHARE_READ excludes writers and deletion for the
        // lifetime of the read-only mapping. The mapping keeps the file open.
        unsafe { memmap2::Mmap::map(&file)? }
    };
    #[cfg(not(all(windows, target_pointer_width = "64")))]
    let bytes = fs::read(path).map_err(read_error)?;
    let d = if verify {
        Dict::open_verified(&bytes)
    } else {
        Dict::open(&bytes)
    }?;
    match cmd.as_str() {
        "bench" => bench::run(&d, rest.get(1), as_json, reverse)?,
        "verify" | "attribution" => {
            let meta: Value = serde_json::from_str(d.metadata()?)?;
            if d.header().format_major == 2
                && (meta["profile"] != "compact"
                    || meta["source"]["profile"] != "compact"
                    || meta["source"]["boundary_tolerance_m"] != 10
                    || meta["source"]["coastline_margin_m"] != 0)
            {
                return Err("invalid compact boundary metadata".into());
            }
            if cmd == "verify" {
                if d.header().format_major == 2 {
                    println!(
                        "OK {:016x} compact boundary_tolerance_m=10 coastline_margin_m=0",
                        d.header().content_xxh3_64
                    )
                } else {
                    println!("OK {:016x}", d.header().content_xxh3_64)
                }
            } else {
                println!("{}", serde_json::to_string_pretty(&meta["source"])?)
            }
        }
        "forward" => {
            let r = d.try_forward(&rest[1])?;
            if as_json {
                println!("{}", output(&r))
            } else {
                println!("{r:#?}")
            }
        }
        "reverse" => {
            let r = d.try_reverse(rest[1].parse()?, rest[2].parse()?, options)?;
            if as_json {
                let mut v = match r.status {
                    ReverseStatus::Resolved(a) => {
                        json!({"status":"Resolved","pref_code":a.pref_code,"lg_code":format!("{:06}",a.lg_code),"muni_idx":a.muni_idx,"match_level":format!("{:?}",a.match_level),"town_idx":a.town_idx,"machiaza_id":a.machiaza_id.map(|i|i.to_string()),"block_num":a.block_num,"block_sub":a.block_sub,"rsdt_num":a.rsdt_num,"rsdt_sub":a.rsdt_sub,"distance_m":a.distance_m,"coord_source":format!("{:?}",a.coord_source),"matched_coord":a.matched_coord.map(|c|json!({"lat_e7":c.lat_e7,"lon_e7":c.lon_e7}))})
                    }
                    ReverseStatus::OutOfRadius {
                        pref_code,
                        lg_code,
                        muni_idx,
                    } => {
                        json!({"status":"OutOfRadius","pref_code":pref_code,"lg_code":format!("{lg_code:06}"),"muni_idx":muni_idx})
                    }
                    s => json!({"status":format!("{s:?}")}),
                };
                v["warnings"] = json!(r.warnings.iter_names().map(|(n, _)| n).collect::<Vec<_>>());
                println!("{v}")
            } else {
                println!("{:?} {:?}", r.status, r.warnings)
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if let Some(io) = e.downcast_ref::<std::io::Error>() {
                eprintln!("jgeocode: ファイル操作に失敗しました ({})", io.kind())
            } else {
                eprintln!("jgeocode: {e}")
            };
            ExitCode::FAILURE
        }
    }
}
