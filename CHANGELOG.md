# Changelog

変更履歴は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) に沿って記録します。
公開日が確定するまでは日付を付けていません。

## [0.2.1] - Unreleased

### Fixed

- 正引きで同じ自治体が重複して曖昧になる問題を修正した。町字候補が 64 件を超えても重複を除いて数え、同じ候補に複数の経路で一致した場合は最良の経路で順位・曖昧理由・共通警告を判定する。公開する候補は従来どおり最大 16 件。
- 枝付き街区の検索を修正した。通常の住居番号と枝付き街区の両方に一致した場合は通常の住居番号を優先し、`BLOCK_INTERPRETATION_CONFLICT` で知らせる。
- 原文の走査を 512 バイトで打ち切った場合に `SCAN_TRUNCATED` を返す。走査末尾で町字の一致が確定できない場合は自治体まで戻し、町字以降を残余に保持する。
- 辞書ビルド時に監査記録の出力に失敗しても新しい辞書だけが残らないよう、辞書を最後に置き換えるようにした。
- GeoJSON の未閉合リング、不正な追加座標、面積がゼロの外環を拒否する。高さなどの追加成分も有限数で、始終点の全成分が一致する必要がある。
- CLI でオプション終端 `--` より後の引数をオプションとして解釈する問題を修正した。

### Documentation

- 辞書の再現ビルドガイドを追加し、性能ベースラインの説明と Rust API の `MatchLevel` の説明を修正した。

### Compatibility

- 0.2.0 の Raw v1/v2・JGPK v1/v2 辞書を引き続き利用できる。正引きの結果や警告が変わる場合がある。
- CLI バイナリは Linux x86_64 GNU と Windows x86_64 MSVC 向けに配布する。macOS ではソースからビルドする。

## [0.2.0] - Unreleased

### Added

- 第4の辞書構成として、町字まで検索できる `--profile compact` を追加した。Raw v2 の識別には `ProfileFlags::COMPACT` と `HAS_REV` を併用する。簡略化と海岸マージン省略はこの構成に含まれ、`attribution` で `boundary_tolerance_m: 10` と `coastline_margin_m: 0` を確認できる。
- 共有境界に 175,906 頂点を挿入してから Visvalingam–Whyatt 法で 10 m 相当に簡略化し、退化した 2,602 リングを保持した（案 α）。内点を原則 1e-5 度に量子化し、セル端は E7 のまま保持した。3,597 セルは元の精度に戻した。25 m の海岸マージンは付けない。
- 自治体別の町字索引 `TrieTownFC` は 32 キー単位の前方圧縮（Y1-32）をゼロコピーで読み取る。新しい外部依存はなく、i686 に対応する。従来の Double-Array と全 1,083,310 キーで比較し、全前方一致の位置・候補・順序の差は 0 件だった。
- `TownSoA` の座標列から欠損値を省き、`GridL1` と `GridL2` の混合セル番号を累積件数とビットマスクから復元する。逆引きは自治体内の緯度順索引 `TownLatIndex` を使う。
- `pack` と `unpack` が完全可逆の JGPK v2 に対応した。自治体間の共有アーク ID、`StringPool` の表示名を参照する町字キー、列分離・差分・バイト転置で圧縮する。復元時に依存順と CRC を検査し、過大な展開を防ぐためサイズと件数を制限する。出力確定前に元の Raw の SHA-256 と照合する。
- 既存の Lite・Standard 住居版・Standard フル版は Raw v1 / JGPK v1 のまま利用できる。旧 CLI が作成した 3 構成のパッケージを復元し、元辞書とバイト単位で一致することを確認した。

### Changed / Breaking Changes (Rust Library API)

- `jgeocode-core` の `GeocodeStatus::Ambiguous` は `Box<AmbiguousDetail<'inp>>` から `AmbiguousDetail<'inp>` の直接保持に変わった。構築時は `Ambiguous(Box::new(detail))` を `Ambiguous(detail)` に変更する。参照でパターンマッチした値は直接使えるため、Box 用の `as_ref()` は不要になる。
- `AmbiguousDetail::candidates` は `Vec<AmbiguousCandidate<'inp>>` から `ArrayVec<AmbiguousCandidate<'inp>, MAX_AMBIGUOUS_CANDIDATES>` に変わった。上限は 16 件。読み取りは `.iter()` または `.as_slice()` を使う。手動で構築する場合は `Default::default()` で初期化し、順位順に `try_push` で格納する。総数は引き続き `total_candidate_count` で取得する。
- 曖昧な検索結果を返す場合もホットパスのヒープ確保は 0 回。結果型のスタック使用量は増えた。v0.1.0 の候補数・順位・CLI の検索結果 JSON 契約は維持した。

### Verified Nationwide Baseline (`compact`, 47 Prefectures)

- 全国 47 都道府県・1,898 自治体・725,718 町字で Raw 77.374 MB。6 / 7 スレッドの SHA-256 は一致し、ピーク RAM は順に 1.614 / 1.603 GB だった。
- 配布サイズは L3 18.310 MB、L9 17.303 MB、L19 15.904 MB。L19 は Lite の 115.537 MB から約 86.2% 削減した。L19 の展開は 1.00 秒、`--verify` 込みで 1.10 秒。全レベルの最大ピーク RAM は圧縮 849 MB、展開 221 MB（十進 MB 単位で切り上げ）。各レベルで 4 / 8 スレッドの出力が一致し、復元後の SHA-256 も元辞書と一致した。
- 正引き 100,000 件で誤一致 0 件（解決 95,605、曖昧 4,395、未解決 0）。逆引きの全走査との比較 155,100 件で不一致 0 件。10 m α 基準との境界比較 79,228 点（全国 51,700、境界ストレス 27,505、海上 23）で差異 0 件。海上の誤吸着も 0 件だった。
- CLI `bench` の P99 は未整列 / 整列の順に正引き 8.2 / 6.1 µs、逆引き 2.4 / 2.0 µs。全条件で 15 µs 未満だった。

### Known Limitations / Notes

- 簡略化前の極小片上の 3,000 点中 143 点が陸地判定から外れた。元データに微小差のあるセル `36949` と `261515` は保持した。いずれもビルド監査で確認できる。海岸付近で従来の境界判定が必要なら Lite または Standard、地番検索には地番を収録した Standard フル版を選ぶ。住居表示実施区域の地番検索（L-04）は引き続き未対応。
- 配布対象はソースコードと Linux x86_64 / Windows x86_64 の CLI バイナリ。辞書・原典は同梱しない。macOS はソースからビルドする。ARM64 バイナリはランナー供給回復後に追加予定。

## [0.1.0]

### Added

- 日本の住所をオフラインで正引き・逆引きする `jgeocode-core`。Raw 辞書を mmap で参照し、検索ホットパスのヒープ確保は 0 回。`--no-default-features` で最小構成にでき、`mmap` と `reverse` を個別に選択可能。i686 Linux のコンパイルを検証。
- `jgeocode-builder` のストリーミング処理。全国 47 都道府県・1,898 自治体、街区・地番 178,953,861 件、住居 21,977,712 件のフル版でピーク 3.221 GB。Lite・住居版は 6 / 7 スレッドで辞書 SHA-256 が一致。
- Lite（283.4 MB）、Standard 住居版（970.9 MB）、Standard フル版（6.260 GB）。Lite の自治体別緯度順索引 `TownLatIndex` により未整列の逆引き P99 を 26.2 µs から 1.8 µs に短縮。
- 完全可逆な JGPK v1（`.jagcp`）と CLI の `pack` / `unpack`。宣言長と展開窓を制限して過大展開を防止。全国フル版の Level 19 は 1,438.9 MB、展開 14.6 秒（SHA-256 照合を含み追加の構造検証を除く）。3 辞書 × 3 レベルで復元後の SHA-256 が一致。
- ABR 市域外座標の監査と任意隔離、ISJ の市域・ABR 基準・基準欠損時の町字別中央値による判定。`verify`、`attribution`、`bench` を含む CLI。配布対象はソースと Linux x86_64（GNU）・Windows x86_64（MSVC）向けの CLI バイナリ。原典・構築済み辞書は同梱しない。

### Verified Nationwide Baseline (47 Prefectures)

[全国実測](eval/baselines/perf_baseline.json) のサイズは十進単位で四捨五入。全 3 辞書で正引き 100,000 件の到達階層での誤一致 0 件（曖昧 4,395 件を正解に含めない）。逆引き全走査との比較は Lite 155,100 件、住居版 153,927 件、フル版 155,073 件で不一致 0 件。海上 23 点の誤吸着 0 件。CLI 正逆 P99 は整列・未整列で 1.1〜6.5 µs（全条件 15 µs 未満）。

### Known Limitations / Planned for v0.2

- macOS ARM64 の事前ビルドバイナリはランナー供給状況の改善後に追加予定。v0.1.0 では macOS（Apple Silicon / Intel）は Rust 1.85.1 以上と C コンパイラを用意し、`cargo build --release -p jgeocode-cli` でソースからビルドする。
- L-04。住居表示と地番を厳密に分離するため、住居表示実施区域の地番検索には未対応。
- 海岸マージンの省略、境界の強い簡略化や量子化を選べる 20 MB 未満のプロファイルは v0.2 以降に検討。
- ISJ Stage B の候補が 1 件なら中央値はその点自身となり、独立した位置検証にはならない。
- ABR 取得時に地番マスター 10 本、地番マスター位置参照 49 本の計 59 本が HTTP 404。未取得分をレコード 0 件とは扱わない。原典の市域外座標は監査し、`quarantine_outside_abr_coords` で隔離できる。
