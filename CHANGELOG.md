# Changelog

変更履歴は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) に沿って記録します。
公開日が確定するまでは日付を付けていません。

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
