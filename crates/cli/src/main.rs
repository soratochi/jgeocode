mod bench;
use jgeocode_core::*;
use serde_json::{Value, json};
use std::{env, fs, path::Path, process::ExitCode};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "jgeocode — オフライン日本住所検索
  build [--profile lite|standard] <source-dir> <file.jagc>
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
fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let cmd = args.next().ok_or("コマンドを指定してください")?;
    let mut rest: Vec<_> = args.collect();
    let commands = [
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
        "bench" | "build" | "forward" => 2,
        "reverse" => 3,
        "verify" | "attribution" => 1,
        _ => return Err(format!("unknown command {cmd}").into()),
    };
    let mut verify = cmd == "verify";
    let mut as_json = false;
    let mut options = ReverseOptions::default();
    let mut lite = false;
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
            ("build", "--profile") => {
                lite = match value()?.as_str() {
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
            ("reverse" | "forward" | "bench", "--json") if inline.is_none() => as_json = true,
            ("reverse" | "forward" | "bench" | "attribution", "--verify") if inline.is_none() => {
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
        let mut result = jgeocode_builder::build_profile(path, lite, None)?;
        Dict::open_verified(&result.bytes)?;
        result.audit["smoke"] = json!({"verified":true});
        if result.audit["source"].get("files").is_some() {
            use std::io::Write;
            let mut log = std::io::BufWriter::new(fs::File::create(
                out.with_file_name("quarantine_coords.jsonl"),
            )?);
            for item in result.quarantine {
                writeln!(log, "{item}")?
            }
            log.flush()?;
        }
        fs::write(out, &result.bytes)?;
        fs::write(
            out.with_file_name("build_audit.json"),
            serde_json::to_vec_pretty(&result.audit)?,
        )?;
        println!("{} ({} bytes)", out.display(), result.bytes.len());
        return Ok(());
    }
    if path.is_dir() {
        return Err("ディレクトリではなく辞書ファイルを指定してください".into());
    }
    let bytes = fs::read(path)
        .map_err(|e| format!("辞書 {} を読み込めません ({})", path.display(), e.kind()))?;
    let d = if verify {
        Dict::open_verified(&bytes)
    } else {
        Dict::open(&bytes)
    }?;
    match cmd.as_str() {
        "bench" => bench::run(&d, rest.get(1), as_json, reverse)?,
        "verify" | "attribution" => {
            let meta: Value = serde_json::from_str(d.metadata()?)?;
            if cmd == "verify" {
                println!("OK {:016x}", d.header().content_xxh3_64)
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
