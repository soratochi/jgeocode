use super::*;
use std::{hint::black_box, time::Instant};

fn measure<T: Copy>(lines: &[T], query: impl Fn(T) -> Result<()>) -> Result<Value> {
    for &s in lines.iter().cycle().take(1000) {
        query(s)?
    }
    let count = lines.len() * 10000usize.div_ceil(lines.len());
    let start = Instant::now();
    for &s in lines.iter().cycle().take(count) {
        query(s)?
    }
    let elapsed = start.elapsed();
    let mut samples = Vec::with_capacity(count);
    for &s in lines.iter().cycle().take(count) {
        let t = Instant::now();
        query(s)?;
        samples.push(t.elapsed().as_nanos() as u64)
    }
    samples.sort_unstable();
    let p = |n: usize| samples[(count * n).div_ceil(100) - 1];
    Ok(
        json!({"queries":count,"queries_per_second":count as f64/elapsed.as_secs_f64(),"p50_ns":p(50),"p95_ns":p(95),"p99_ns":p(99)}),
    )
}
pub fn run(d: &Dict<'_>, path: Option<&String>, compact: bool, reverse: bool) -> Result<()> {
    let input = match path {
        Some(p) => fs::read_to_string(p)?,
        None if reverse => "35.6895,139.6917\n35.4,139.85\n35.61,139.77".into(),
        None => {
            "東京都新宿区西新宿2-8-1\n未登録市\n京都府京都市中京区\n東京都八王子市三崎町4-11".into()
        }
    };
    let mut lines: Vec<_> = input
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|s| !s.is_empty())
        .collect();
    if lines.is_empty() {
        return Err("計測対象の住所がありません".into());
    }
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    let (unsorted, sorted) = if reverse {
        let mut coords = lines
            .iter()
            .map(|s| -> Result<(f64, f64)> {
                let (a, b) = s.split_once(',').ok_or("lat,lon")?;
                Ok((a.trim().parse()?, b.trim().parse()?))
            })
            .collect::<Result<Vec<_>>>()?;
        for key in [
            "resolved",
            "sea_or_outside",
            "undetermined",
            "out_of_radius",
            "invalid_input",
        ] {
            counts.insert(key, 0);
        }
        for &(y, x) in &coords {
            use ReverseStatus::*;
            let key = match d.try_reverse(y, x, ReverseOptions::default())?.status {
                FeatureDisabled => return Err("FeatureDisabled: reverse feature required".into()),
                Unsupported => return Err("Unsupported: dictionary has no reverse index".into()),
                Resolved(_) => "resolved",
                SeaOrOutside => "sea_or_outside",
                UndeterminedArea => "undetermined",
                OutOfRadius { .. } => "out_of_radius",
                InvalidInput => "invalid_input",
            };
            *counts.entry(key).or_default() += 1;
        }
        let query = |(y, x)| {
            let r = d.try_reverse(y, x, ReverseOptions::default())?;
            if matches!(r.status, ReverseStatus::Unsupported) {
                return Err("Unsupported".into());
            }
            black_box(r);
            Ok(())
        };
        let u = measure(&coords, query)?;
        coords.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        (u, measure(&coords, query)?)
    } else {
        for key in ["resolved", "ambiguous", "unresolved"] {
            counts.insert(key, 0);
        }
        for s in &lines {
            let key = match d.try_forward(s)?.status {
                GeocodeStatus::Resolved(_) => "resolved",
                GeocodeStatus::Ambiguous(_) => "ambiguous",
                GeocodeStatus::Unresolved(_) => "unresolved",
            };
            *counts.entry(key).or_default() += 1;
        }
        let query = |s: &str| {
            black_box(d.try_forward(black_box(s))?);
            Ok(())
        };
        let u = measure(&lines, query)?;
        lines.sort_unstable();
        (u, measure(&lines, query)?)
    };
    let result = json!({"status_counts":counts,"mode":if reverse{"reverse"}else{"forward"},"input_count":lines.len(),"synthetic":path.is_none(),"warmup":1000,"unsorted":unsorted,"sorted":sorted});
    if compact {
        println!("{result}")
    } else {
        println!("{}", serde_json::to_string_pretty(&result)?)
    }
    Ok(())
}
