# jgeocode

純 Rust のオフライン日本住所ジオコーダ。Phase 2b では ABR・ISJ に自治体境界を組み合わせ、正引きと逆引きを行う。Rust 1.85 以上、little endian。MIT OR Apache-2.0。

```sh
cargo run -p jgeocode-cli -- build eval/fixtures/mini_dict mini.jagc
cargo run -p jgeocode-cli -- verify mini.jagc
cargo run -p jgeocode-cli -- attribution mini.jagc
cargo run -p jgeocode-cli -- forward mini.jagc "東京都新宿区西新宿2-8-1"
cargo test --workspace
```

サンプルの座標と町字ID、住所の組み合わせはテスト用の合成値。実際の位置判定には使用しない。全国原典での性能・メモリ使用量は未検証。逆引きの検証には専用の合成境界を使用している。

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

分割 CSV の同一原典 ID に矛盾があればビルドを中止する。別 ID が一つの検索キーに対応する場合は有効座標を優先し、同条件では原典 ID の辞書順で先頭を採用する。集約された行のうち、代表点と同一座標・異なる座標・どちらかの座標欠損をそれぞれ `stats.merged_same_coord`、`merged_different_coord`、`merged_missing_coord` に記録する。住居番号の本番または枝番が格納幅を超える場合は該当行を除外し、`rsdt_primary_overflow` または `rsdt_sub_overflow` に記録する。

## 逆引き

[逆引き用の合成例](eval/fixtures/reverse_dict/) は実際の行政界や海岸線を表すものではない。以下はリポジトリ直下で実行する。出力先の `tmp` は事前に作成する。

```sh
cargo build --release -p jgeocode-cli
target/release/jgeocode build eval/fixtures/reverse_dict tmp/standard.jagc
target/release/jgeocode build --profile lite eval/fixtures/reverse_dict tmp/lite.jagc
target/release/jgeocode verify tmp/standard.jagc
target/release/jgeocode reverse --verify --json tmp/standard.jagc 35.6895 139.6917
target/release/jgeocode reverse tmp/standard.jagc 35.61 139.77 --no-coastal-margin
target/release/jgeocode reverse tmp/standard.jagc 33.94 135.94 --max-distance-m 100 --strict-radius
target/release/jgeocode bench --mode reverse --json tmp/standard.jagc
```

- 入力ディレクトリの `boundary.geojson` を自動検出する。UTF-8 の FeatureCollection で、経度・緯度の順に Polygon または MultiPolygon を記述する。外環を先頭に、穴をその後に置く。属性 `lg_code` はチェック桁付き6桁、`N03_007` は先頭ゼロを含む5桁の文字列に対応する。所属未定地は値に null を指定する。末尾3桁が 000 の5桁コードと住所辞書にない自治体の陸地も未定地として扱う。未収録コードは `spatial.unknown_lg_codes` に記録する。町字がない現行自治体は自治体のみ登録する。
- 分割 CSV では名寄せ後の ISJ 補完候補だけを原陸地と海側マージンの両方で検査し、辺上と頂点上も受け付ける。ABR 正本には座標の基本検査を適用する。境界ファイルは CSV のハッシュ検査対象外。出典や加工内容は `source.json` に含める。
- `coastal_margin_m` をマニフェスト直下に指定できる（既定25、0で無効）。陸地マスクを引いた外側だけを別レイヤに格納する。水域の区別には境界形状を使い、湖沼等の穴も水域とする。原陸地の重複は未定地、自治体コード昇順の順で判定し、重複した組数を `spatial.overlapping_municipality_pairs` に記録する。生成時のバッファは局所平面近似で、密な外環では膨張処理を二段階に分け、中間形状だけを簡略化する。海峡の等距離線は重複域の周囲を半径の2倍まで切り出し、距離差を三角形上で適応分割した近似。検索は E7 整数グリッドと半開区間の内外判定を使う。
- 既定の探索半径は500 m。範囲内に点がなければ自治体のみを返し、`--strict-radius` では OutOfRadius を返す。距離は GRS80 の局所曲率による近似値。競合は MatchLevel の大きい順（号、街区、町字）、同じ階層なら行 ID の小さい順に解決する。海上マージンを使いたくないときは `--no-coastal-margin` を指定する。
- Lite は街区・住居・座標差分のオーバーフロー列・逆引き点・R-Tree を省略し、境界を簡略化する。逆引きでは自治体内の町字代表点を走査し、正引きでは町字に続く番地や建物名を原文のまま residual に残す。逆引きのエラーを区別するには `try_reverse` を使う。互換 API の `reverse` は辞書読取エラーを Unsupported にする。
- 逆引きベンチの任意入力は UTF-8、ヘッダなしの1行1組 `緯度,経度`。省略時は合成3地点を使用する。座標のパースとソートは計測外。判定例は [reverse_golden.jsonl](eval/datasets/reverse_golden.jsonl) に収録している。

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

正引きでは `GeocodeStatus` と `match_level` を確認する。町字や番地が一致しないときも、自治体など一致した範囲を返す。都道府県のみ一致した場合は `lg_code = 0`、`muni_idx = u16::MAX`。競合時には候補ごとの到達階層と件数を返し、詳細は最大 16 件に制限する。逆引きは feature 無効時に `FeatureDisabled`、有効時も境界を含まない辞書では `Unsupported` を返す。

## 回帰試験

[正引き 200 件](eval/datasets/forward_golden.jsonl) は設計例 18 件と、全角数字・区切り文字を変えた派生 182 件。地理的な網羅性や実測精度を示すものではない。誤った一意確定に加え、指定の残余・警告・通り名も検査する。

```sh
cargo test -p jgeocode-format
cargo test -p jgeocode-core --no-default-features
cargo test -p jgeocode-core --no-default-features --features mmap
cargo test -p jgeocode-core --no-default-features --features mmap,reverse
cargo test --test zero_alloc -- --test-threads=1
```

### CLI と実データの設定

- 上の合成例では正引きの `coord` と逆引きの `matched_coord` を整数の `{"lat_e7":356895000,"lon_e7":1396917000}` で返す。単位は 10⁻⁷ 度。
- 数値をパースできない場合や未知のオプションは終了コード 1。逆引きで解釈可能な範囲外の値（NaN、inf、負距離）は終了コード 0 で `InvalidInput` を返す。`--max-distance-m=500` と末尾の `--help` も使用できる。
- bench の `status_counts` は入力1巡分。CLI の既定 feature は reverse。逆引きベンチは機能無効時に `FeatureDisabled`、非対応辞書で `Unsupported` を表示し終了コード 1 を返す。
- source.json の `mask_outside_municipalities: true` は収録外自治体を海岸マージンから差し引き、検索対象から除く。`omit_conflicting_parcel_ids: true` は属性が矛盾する地番 ID を全行除外し、監査 stats の omitted_parcel_ids と omitted_parcel_rows に記録する。両設定とも既定値は false。処理別の経過時間は環境変数 JGEOCODE_TIMINGS=1 で標準エラーに出力する。

## Phase 4b 配布と全国検証

```sh
jgeocode pack mini.jagc mini.jagcp --level 9 --threads 4 --json
jgeocode unpack mini.jagcp restored.jagc --threads 4 --verify --json
```

配布用の JGPK v1 は 4 MiB ごとに独立した Zstd フレームを格納する。圧縮レベルは 3・9（既定）・19、並列度は 1〜8。展開時は宣言サイズと CRC、元の XXH3 と SHA-256 を照合し、成功後に出力を公開する。`--verify` はさらに辞書構造を検査する。信頼できる配布元のハッシュは別途確認すること。CLI のビルドには zstd-sys 用の C コンパイラも必要。core は引き続き Raw の .jagc を直接参照する。

Lite の Raw v1 任意セクション `TownLatIndex`（18）は自治体別の u32 オフセットと、緯度・経度・町字 ID 順の自治体内行番号（通常 u16、町字が 65,536 件を超える自治体があれば u32）を持つ。索引なしの旧 Lite は全走査で読める。既存の境界簡略化・25 m 海岸マージンは維持した。

### 全国47都道府県での測定例

[計測条件と詳細](eval/baselines/perf_baseline.json) は release ビルドの値。サイズは十進 MB。展開速度は SHA-256 照合を含み、追加の辞書構造検証を除く。

|辞書|Raw MB|L9 MB|L19 MB|L19 展開 MB/s|逆引き P99 µs 未整列 / 整列|
|---|---:|---:|---:|---:|---:|
|Lite|283.37|146.79|115.54|500.4|1.8 / 1.1|
|Standard 住居|970.92|410.27|353.20|458.9|5.1 / 3.8|
|Standard フル|6260.19|1624.17|1438.94|429.6|6.5 / 4.5|

Lite の索引は 401,714 B。51,700 点で未整列 P99 は 26.2 → 1.8 µs。半径 500 m、5 km、無制限の計 155,100 比較で線形走査との差は 0 件。

自治体境界の検証時は市域外の ABR 座標を監査し、ISJ の照合先から外す。原典の座標自体は既定で保持する。`source.json` に `"quarantine_outside_abr_coords": true` を指定すると欠損扱いにして隔離する。フル版の市域外は町字 31、街区 71、地番 228,083、住居 100,291 行。

ISJ 補完ではまず市域外を隔離する。次に同一町字の市域内 ABR 子座標か代表点があれば、そのいずれかから既定 5 km 以内に限る。両方がない場合だけ、市域内の補完候補の緯度・経度別中央値を使う。偶数件は中央 2 値の平均を E7 整数へ切り捨てる。1 件だけの場合はその点自身が中央値となるため、独立した裏付けはない。

フル版での補完は 3,883,614 件。うち代表点のみ 2,391,523 件、ABR 基準なし 236,938 件をそれぞれ `isj_supplements_town_rep_only`、`isj_supplements_no_abr_ref` に分離した。隔離は初回の 239,163 件から 2,225 件となった。中央値からの距離超過は `isj_median_distance` と記録する。
