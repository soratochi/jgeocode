# jgeocode

純 Rust のオフライン日本住所ジオコーダ。Phase 2a では ABR・ISJ から Standard-Raw 辞書を構築し、正引きを行う。Rust 1.85 以上、little endian。MIT OR Apache-2.0。

```sh
cargo run -p jgeocode-cli -- build eval/fixtures/mini_dict mini.jagc
cargo run -p jgeocode-cli -- verify mini.jagc
cargo run -p jgeocode-cli -- attribution mini.jagc
cargo run -p jgeocode-cli -- forward mini.jagc "東京都新宿区西新宿2-8-1"
cargo test --workspace
```

サンプルの座標と町字ID、住所の組み合わせはテスト用の合成値。実際の位置判定には使用しない。全国原典での性能・メモリ使用量は未検証。逆引き空間探索は未実装。

## 辞書の作成

### 結合済み形式（従来互換）

`build` の入力ディレクトリには [mini_dict](eval/fixtures/mini_dict/) と同じ UTF-8 の結合済み CSV と出典 JSON を置く。

- `abr.csv` は住居番号ごとに 1 行、住居番号のない街区・地番は 1 行。地番の枝番は `branch` に入れる。緯度・経度は 1 度を 10,000,000 とする整数の組で、両列が空なら座標なし。
- `stem` と `chome` は丁目付きの町字で併記する。`aliases` は縦棒区切りで、丁目付きなら語幹、その他は町字の別名を指定する。
- `source.json` に名称・基準日・URL・ライセンス・加工内容を記録する。`sha256` がある場合は CSV の生バイト列と照合する。辞書と同じディレクトリに `build_audit.json` が出力される。

### ABR と ISJ の分割 CSV

[合成マニフェスト](eval/fixtures/abr_isj_sample/source.json) は検証用。実データでは出典・ライセンス・加工内容を差し替える。ZIP はあらかじめ展開し、展開後の CSV ごとに `files` の項目を作る。

- `file` は入力ディレクトリ内の相対パス。別地域の CSV を同じ `kind` で複数登録できる。`encoding` は UTF-8（既定、BOM 可）または Shift_JIS（CP932）。
- `url` は HTTPS の配布元 URL、`snapshot` は YYYYMMDD の整数。ABR は全体の基準日と同日、ISJ はそれ以前または同日。`sha256` は改行や BOM も含むファイル全体の16進ダイジェスト。オフラインで URL の形式、日付、ハッシュを検査する。URL の到達性やマニフェストの真正性は検査しない。
- 必須の `mt_city`、`mt_town` に加え、`mt_rsdtdsp_blk`、`mt_rsdtdsp_rsdt`、`mt_parcel` と、自治体以外の各 `_pos` を受け付ける。位置は十進度の `rep_lat` と `rep_lon` を使う。ID 列は先頭ゼロを維持する。投影座標からの変換は行わない。
- [国交省の位置参照情報](https://nlftp.mlit.go.jp/isj/data.html) は `isj_town` と `isj_block`。市区町村コードのない街区行では、都道府県名と市区町村名から自治体が一意に決まることを要求する。削除履歴を除外し、町字名・街区番号等の一致が一意な欠損だけを補完する。住所体系が町字と異なる行、非数値地番、3段目のある地番は採用せず集計する。
- `margin_km` はマニフェスト直下の非負数で既定は 5。信頼できる ABR 街区・号等の点がある町字では、その外接矩形を緯度経度ごとに概算距離で広げ、外側の ISJ 候補を隔離する。ポリゴン判定は既定で無効。`build_with_validator` に `SpatialValidator` を渡せる。

```sh
cargo build --release -p jgeocode-cli
target/release/jgeocode build eval/fixtures/abr_isj_sample sample.jagc
target/release/jgeocode verify sample.jagc
target/release/jgeocode forward --json sample.jagc "例示市中央区朝町1丁目8-1"
target/release/jgeocode bench --json sample.jagc
target/release/jgeocode bench --verify sample.jagc addresses.txt
```

ビルド中は OS の一時ディレクトリに自治体別の中間ファイルを作る。ID 結合用の表は自治体ごとに破棄する。最終出力列と辞書バイト列、隔離ログはメモリに保持する。同じ出力先の `build_audit.json` と分割 CSV 用の `quarantine_coords.jsonl` は毎回上書きする。`stats.abr_missing` は補完前の欠損数、`missing_coords` は補完後の欠損数。`isj_collisions` は衝突によりスキップした ISJ 行数、`expansion_over_limit` は展開が16キーを超えた町字数。監査のために数え、検索候補を切り捨てない。

`bench` は UTF-8 の1行1住所を入力順と文字列ソート順で比較する。ファイル省略時は合成4住所を使う。各順序で1,000件ウォームアップし、全行を繰り返して最低10,000件を計測する。スループットと、時計読取を含む単発の P50・P95・P99（ns）は別々に計測する。辞書や入力の読込、ソート時間は含めない。既定は整形 JSON、`--json` は1行 JSON。

## 利用上の注意

### Phase 1.1 の CLI

日常の高速実行では `forward` と `attribution` は `Dict::open()` を使う。本文全体のハッシュを検査しないため、本文の破損を検出できず誤った結果が返る場合がある。初回利用時や更新後の破損検証には `jgeocode verify` または `--verify` を使う。これらは `open_verified()` で本文ハッシュと構造を検証し、異常時は終了コード 1 を返す。旧辞書では空白入り行政キーが不足するため再ビルドを推奨する。

```sh
jgeocode forward --verify --json mini.jagc "東京都 新宿区 西新宿 2-8-1"
jgeocode attribution --verify mini.jagc
jgeocode verify mini.jagc
jgeocode reverse mini.jagc 35.69 139.69
```

`forward` の通常表示は従来の Rust 形式。`--json` は status、warnings、input_byte_len と結果を出力し、自治体コード・町字 ID は先頭ゼロを保持する文字列にする。曖昧時は全候補数と順位付き候補を返す。先頭候補も確定扱いにしない。実在する無丁目町字がない語幹単独入力は自治体止まりとし、語幹を残余に保持する。未一致の後続区切りや空白は matched_raw と residual の間に残る場合がある。

監査修正前の試作辞書はルートマーカーと都道府県キーが異なるため、上の build コマンドで再生成する。監査修正後のルートは check = 0、空きノードは u32::MAX。CSR のオフセットは空の子範囲を許すため非減少、各親の範囲内の検索キーは狭義増加とする。

辞書の列読取エラーと通常の住所未一致を区別するには `Dict::try_forward` を使う。互換 API の `geocode` では列読取エラーを `UnresolvedReason::InvalidDictionary` として返す。構造全体の検証は初回の `open_verified` で行う。自治体候補が 32 件を超えた場合は自治体の曖昧結果を返す。町字候補は有効な境界を決定した後で収集し、64 件を超えても候補用バッファを拡張しない。

`Dict::from_bytes` と `Dict::open` はヘッダとディレクトリを検査し、列ビューまたはその読取エラーを起動時に保持する。外部で生成した辞書の検証には `Dict::open_verified` または CLI の `verify` を使う。8 バイトに整列していない入力は読み込み時に整列済み領域へコピーされる。`mmap` 使用中はファイルを変更・切り詰めないこと。

正引きでは `GeocodeStatus` と `match_level` を確認する。町字や番地が一致しないときも、自治体など一致した範囲を返す。都道府県のみ一致した場合は `lg_code = 0`、`muni_idx = u16::MAX`。競合時には候補ごとの到達階層と件数を返し、詳細は最大 16 件に制限する。逆引きは feature 無効時に `FeatureDisabled`、有効時も本辞書では `Unsupported` を返す。

## 回帰試験

[正引き 200 件](eval/datasets/forward_golden.jsonl) は設計例 18 件と、全角数字・区切り文字を変えた派生 182 件。地理的な網羅性や実測精度を示すものではない。誤った一意確定に加え、指定の残余・警告・通り名も検査する。

```sh
cargo test -p jgeocode-format
cargo test -p jgeocode-core --no-default-features
cargo test -p jgeocode-core --no-default-features --features mmap
cargo test -p jgeocode-core --no-default-features --features mmap,reverse
cargo test --test zero_alloc -- --test-threads=1
```
