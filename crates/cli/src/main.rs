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
    let cmd = args.next().ok_or(HELP)?;
    let mut rest: Vec<_> = args.collect();
    let commands = [
        "bench",
        "build",
        "forward",
        "attribution",
        "verify",
        "reverse",
    ];
    if commands.contains(&cmd.as_str()) && rest.len() == 1 || !commands.contains(&cmd.as_str()) {
        let flag = if commands.contains(&cmd.as_str()) {
            &rest[0]
        } else {
            &cmd
        };
        match flag.as_str() {
            "-h" | "--help" | "help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("jgeocode {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => {}
        }
    }
    let mut verify = cmd == "verify";
    let mut as_json = false;
    let mut options = ReverseOptions::default();
    let mut lite = false;
    let mut reverse = false;
    if matches!(cmd.as_str(), "reverse" | "bench" | "build") {
        let mut args = std::mem::take(&mut rest).into_iter();
        while let Some(arg) = args.next() {
            match (cmd.as_str(), arg.as_str()) {
                ("build", "--profile") => {
                    lite = match args.next().as_deref() {
                        Some("lite") => true,
                        Some("standard") => false,
                        _ => return Err(HELP.into()),
                    }
                }
                ("bench", "--mode") => {
                    reverse = match args.next().as_deref() {
                        Some("reverse") => true,
                        Some("forward") => false,
                        _ => return Err(HELP.into()),
                    }
                }
                ("reverse", "--strict-radius") => options.allow_municipality_only = false,
                ("reverse", "--no-coastal-margin") => options.allow_coastal_margin = false,
                ("reverse", "--max-distance-m") => {
                    options.max_distance_m = args.next().ok_or(HELP)?.parse()?
                }
                ("reverse", "--verify") => verify = true,
                ("reverse", "--json") => as_json = true,
                _ => rest.push(arg),
            }
        }
    }
    if matches!(cmd.as_str(), "bench" | "forward" | "attribution") {
        while let Some(flag) = rest.first() {
            match flag.as_str() {
                "--verify" => verify = true,
                "--json" if cmd == "forward" || cmd == "bench" => as_json = true,
                _ => break,
            }
            rest.remove(0);
        }
    }
    if cmd == "bench" {
        while let Some(flag) = rest.last() {
            match flag.as_str() {
                "--json" => as_json = true,
                "--verify" => verify = true,
                _ => break,
            }
            rest.pop();
        }
    }
    let expected = match cmd.as_str() {
        "bench" if rest.len() == 1 => 1,
        "bench" | "build" | "forward" => 2,
        "reverse" => 3,
        "verify" | "attribution" => 1,
        _ => return Err(HELP.into()),
    };
    while rest.len() > expected {
        match rest.last().map(String::as_str) {
            Some("--verify") if matches!(cmd.as_str(), "bench" | "forward" | "attribution") => {
                verify = true
            }
            Some("--json") if cmd == "forward" || cmd == "bench" => as_json = true,
            _ => return Err(HELP.into()),
        }
        rest.pop();
    }
    if rest.len() != expected {
        return Err(HELP.into());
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
        let mut result = jgeocode_builder::build_profile(path, lite, None)?;
        Dict::open_verified(&result.bytes)?;
        result.audit["smoke"] =
            json!({"verified":true,"forward":null,"ambiguous":null,"reverse":null,"sea":null});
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
                        json!({"status":"Resolved","pref_code":a.pref_code,"lg_code":format!("{:06}",a.lg_code),"muni_idx":a.muni_idx,"match_level":format!("{:?}",a.match_level),"town_idx":a.town_idx,"machiaza_id":a.machiaza_id.map(|i|i.to_string()),"block_num":a.block_num,"block_sub":a.block_sub,"rsdt_num":a.rsdt_num,"rsdt_sub":a.rsdt_sub,"distance_m":a.distance_m,"coord_source":format!("{:?}",a.coord_source),"matched_coord":a.matched_coord.map(|c|c.to_f64())})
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
