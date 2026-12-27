mod common;
use common::*;
use jgeocode_core::{AmbiguityReason, MatchLevel};
use jgeocode_core::{Dict, GeocodeStatus};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
struct Counter;
static COUNT: AtomicUsize = AtomicUsize::new(0);
fn bump() {
    COUNT.fetch_add(1, Relaxed);
}
#[global_allocator]
static GLOBAL: Counter = Counter;
// SAFETY: all requests are forwarded unchanged to System, with no allocating instrumentation.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        bump();
        // SAFETY: forwards the caller's valid layout.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: the same System allocator created p using l.
        unsafe { System.dealloc(p, l) }
    }
}
#[test]
fn zero_alloc() {
    COUNT.store(0, Relaxed);
    let control = std::hint::black_box(Box::new(123u64));
    assert!(COUNT.load(Relaxed) > 0);
    drop(control);
    for n in [32, 33] {
        let mut body = String::new();
        for (i, code) in (130000..140000)
            .filter(|&v| jgeocode_format::validate_lg_code(v))
            .take(n)
            .enumerate()
        {
            body += &row(code, "試験市", 1, if i == 0 { "本町" } else { "東町" })
        }
        let bytes = fixture(&body).unwrap().bytes;
        let d = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let result = d.geocode("試験市本町1");
        let allocations = COUNT.load(Relaxed);
        if n == 32 {
            assert!(
                matches!(result.status,GeocodeStatus::Resolved(a) if a.match_level==MatchLevel::Block)
            );
            assert_eq!(allocations, 0)
        } else {
            assert!(
                matches!(result.status,GeocodeStatus::Ambiguous(a) if a.total_candidate_count==33&&a.reason==AmbiguityReason::MultipleMunicipalities&&a.candidates.len()==16)
            )
        }
    }
    for n in [64, 65] {
        let mut body = String::new();
        for id in 1..=n {
            body += &row(131041, "新宿区", id, "本町")
        }
        body += &row(131041, "新宿区", n + 1, "本町東");
        let bytes = fixture(&body).unwrap().bytes;
        let d = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let r = d.geocode("新宿区本町東1");
        assert_eq!(COUNT.load(Relaxed), 0);
        assert!(
            matches!(r.status,GeocodeStatus::Resolved(a) if a.match_level==MatchLevel::Block&&a.machiaza_id.unwrap().0==n+1)
        );
        assert!(
            matches!(d.geocode("新宿区本町1").status,GeocodeStatus::Ambiguous(a) if a.total_candidate_count as u32==n&&a.reason==AmbiguityReason::MultipleTowns&&a.candidates.len()==16)
        )
    }
    let data = jgeocode_builder::build("../../eval/fixtures/mini_dict")
        .unwrap()
        .bytes;
    let d = Dict::open_verified(&data).unwrap();
    let long = format!("新宿区西新宿2-8-1 {}", "配送メモ".repeat(4096));
    for addr in [
        "東京都新宿区西新宿2-8-1",
        "京都市中京区河原町通三条上る東入恵比須町424",
        "小笠原村106160-2048",
        "札幌市中央区北1西2-3-4",
        "東京都新宿区西新宿",
        &long,
    ] {
        assert!(matches!(d.geocode(addr).status, GeocodeStatus::Resolved(_)));
        let expected = if addr.ends_with("西新宿") {
            MatchLevel::Municipality
        } else if addr.contains("新宿") {
            MatchLevel::Rsdt
        } else {
            MatchLevel::Block
        };
        COUNT.store(0, Relaxed);
        for _ in 0..1000 {
            assert!(matches!(
                std::hint::black_box(d.geocode(addr)).status,
                GeocodeStatus::Resolved(a) if a.match_level==expected
            ))
        }
        assert_eq!(COUNT.load(Relaxed), 0)
    }
}
