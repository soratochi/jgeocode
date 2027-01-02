mod bench;
mod pack;
mod transform;
use jgeocode_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
const AUDIT: &str = "build_audit.json";
const QUARANTINE: &str = "quarantine_coords.jsonl";
const UNVERIFIED_LOG: &str =
    "監査記録と隔離ログの対応を確認できません。別の出力ディレクトリを指定してください";

fn file_sha256(path: &Path) -> Result<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("expected a regular file".into());
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn quarantine_owner(out: &Path, dict: &Path, log: &Path) -> Result<Value> {
    let name = out
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("invalid output name")?;
    Ok(json!({
        "filename_sha256": format!("{:x}", Sha256::digest(name.as_bytes())),
        "dictionary_sha256": file_sha256(dict)?,
        "log_sha256": file_sha256(log)?,
    }))
}

// Called under the publication lock, before moving either previous log.
fn check_quarantine(out: &Path) -> Result<()> {
    let log = out.with_file_name(QUARANTINE);
    let audit = out.with_file_name(AUDIT);
    let exists = |path: &Path| match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(std::io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    };
    let old: Value = if exists(&audit)? {
        serde_json::from_reader(std::io::BufReader::new(fs::File::open(audit)?))?
    } else {
        Value::Null
    };
    let owner = old.get("quarantine_owner");
    if !exists(&log)? && owner.is_none() && old["source"].get("files").is_none() {
        return Ok(());
    }
    let recorded = owner.ok_or("missing quarantine owner")?;
    if *recorded != quarantine_owner(out, out, &log)? {
        return Err("quarantine owner mismatch".into());
    }
    Ok(())
}

// The dictionary rename is the commit point. Reserve a sibling directory
// exclusively so concurrent publishers cannot overwrite recovery files.
fn publish_build(staged: &Path, out: &Path, audit: &Path, log: Option<&Path>) -> Result<()> {
    let backup = out.with_file_name(".jgeocode-build-backup");
    fs::create_dir(&backup)?;
    let mut undo = Vec::with_capacity(2);
    let publish = (|| -> Result<()> {
        check_quarantine(out).map_err(|_| UNVERIFIED_LOG)?;
        for (src, name) in [(Some(audit), AUDIT), (log, QUARANTINE)] {
            let dest = out.with_file_name(name);
            let old = match fs::symlink_metadata(&dest) {
                Ok(meta) if meta.is_file() => {
                    let saved = backup.join(name);
                    fs::rename(&dest, &saved)?;
                    Some(saved)
                }
                Ok(_) => return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput).into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            // A single-input build retires the old log only on commit.
            let installed = src.map(|path| fs::rename(path, &dest)).transpose();
            if old.is_some() || matches!(installed, Ok(Some(()))) {
                undo.push((dest, old));
            }
            installed?;
        }
        fs::rename(staged, out)?;
        Ok(())
    })();
    let mut failed = false;
    for (dest, old) in undo.into_iter().rev() {
        let cleanup = match (publish.is_ok(), old) {
            (true, Some(saved)) => fs::remove_file(saved),
            (false, Some(saved)) => fs::rename(saved, dest),
            (false, None) => fs::remove_file(dest),
            _ => Ok(()),
        };
        failed |= cleanup.is_err();
    }
    if failed || fs::remove_dir(&backup).is_err() {
        if publish.is_err() {
            return Err("出力の復元を確認してください (.jgeocode-build-backup)".into());
        }
        eprintln!("jgeocode: 出力済みですが .jgeocode-build-backup の削除に失敗しました");
    }
    publish?;
    Ok(())
}

#[test]
fn failed_dictionary_rename_restores_both_logs() {
    let dir = env::temp_dir().join(format!("jgeocode-rollback-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let out = dir.join("old.jagc");
    fs::write(&out, "original").unwrap();
    let audit = dir.join("audit.part");
    let log = dir.join("log.part");
    let old_log = dir.join(QUARANTINE);
    fs::write(&old_log, "previous").unwrap();
    let owner = quarantine_owner(&out, &out, &old_log).unwrap();
    let record = json!({"quarantine_owner":owner}).to_string();
    fs::write(dir.join(AUDIT), &record).unwrap();
    for new_log in [Some(log.as_path()), None] {
        fs::write(&audit, "new").unwrap();
        if let Some(path) = new_log {
            fs::write(path, "new").unwrap();
        }
        // Fail only the final rename, after installing or retiring the log.
        assert!(publish_build(&dir.join("missing.part"), &out, &audit, new_log).is_err());
        assert!(!audit.exists() && !log.exists());
        assert_eq!(fs::read(&out).unwrap(), b"original");
        assert_eq!(fs::read(&old_log).unwrap(), b"previous");
        assert_eq!(fs::read_to_string(dir.join(AUDIT)).unwrap(), record);
    }
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    fs::remove_dir_all(dir).unwrap();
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
    let mut result = if compact {
        jgeocode_builder::build_compact(path, &file, &mut log)?
    } else {
        jgeocode_builder::build_with_log(path, lite, &file, &mut log)?
    };
    log.flush()?;
    log.get_ref().sync_all()?;
    drop(log);
    {
        #[cfg(all(windows, target_pointer_width = "64"))]
        bound_verification(&file, 3 << 30)?;
        // SAFETY: this fresh private file has a single writer. All buffered
        // writes have finished and the mapping is dropped before publication.
        let bytes = unsafe { memmap2::Mmap::map(&file)? };
        Dict::open_verified(&bytes)?;
    }
    file.sync_all()?;
    drop(file);
    result.audit["smoke"] = json!({"verified":true});
    let split = result.audit["source"].get("files").is_some();
    if split {
        result.audit["quarantine_owner"] = quarantine_owner(out, &pending.0, &staged_log.0)?;
    }
    let audit_path = out.with_extension(format!("audit.{}.part", std::process::id()));
    let handle = fs::File::create_new(&audit_path)?;
    let staged_audit = Pending(audit_path);
    let mut audit = handle;
    audit.write_all(&serde_json::to_vec_pretty(&result.audit)?)?;
    audit.sync_all()?;
    drop(audit);
    publish_build(
        &pending.0,
        out,
        &staged_audit.0,
        split.then_some(staged_log.0.as_path()),
    )?;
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
    let known = commands.contains(&cmd.as_str());
    let mut options = rest.iter().take_while(|s| *s != "--");
    if matches!(cmd.as_str(), "help" | "--help" | "-h")
        || known && (options.any(|s| matches!(s.as_str(), "-h" | "--help")) || rest == ["help"])
    {
        println!("{HELP}");
        return Ok(());
    }
    if matches!(cmd.as_str(), "--version" | "-V")
        || known && (rest == ["--version"] || rest == ["-V"])
    {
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
            (_, "--") if inline.is_none() => {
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
        let result = build_checked(path, lite, compact, out)?;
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
