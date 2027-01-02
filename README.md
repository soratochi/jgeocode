# jgeocode

日本の住所と座標をオフラインで相互検索する Rust ライブラリと CLI です。住所は一致した階層と未消費の原文を返し、複数の候補があれば曖昧な結果として返します。逆引きは自治体境界を先に判定し、辞書に海岸マージンがある場合はそれも考慮します。Raw 辞書は mmap で直接参照でき、検索ホットパスでヒープを確保しません。

**v0.2.1** はソースコードと Linux x86_64 GNU・Windows x86_64 MSVC・macOS ARM64 向けの CLI バイナリを配布します。原典と構築済み辞書は含みません。下記の合成例で試した後、実利用には各提供元の規約を確認・同意のうえ、辞書を自分で構築してください。

[変更履歴](CHANGELOG.md) · [全国計測値](eval/baselines/perf_baseline.json) · [MIT](LICENSE-MIT) または [Apache-2.0](LICENSE-APACHE)

## Quickstart

ソースから試す場合はリポジトリ直下で実行します。Rust 1.85.1 以上（Edition 2024）、little endian、CLI には zstd-sys をビルドできる C コンパイラが必要です。全国フル版には 64bit 環境を使用してください。以下の `jgeocode` はビルドした `target/release/jgeocode`（Windows は `.exe`）か、展開した CLI を指します。実行ファイルを直接指定しても使えます。

```sh
cargo build --locked --release -p jgeocode-cli
jgeocode --version
jgeocode build --profile standard eval/fixtures/reverse_dict demo.jagc
jgeocode verify demo.jagc
jgeocode attribution --verify demo.jagc
jgeocode forward --json demo.jagc "東京都新宿区試験町1-1"
jgeocode reverse --json demo.jagc 35.6895 139.6917
jgeocode bench --mode forward --json demo.jagc
jgeocode bench --mode reverse --json demo.jagc
jgeocode pack demo.jagc demo.jagcp --level 9 --threads 2
jgeocode unpack demo.jagcp restored.jagc --verify
```

正引きは原文の先頭 512 バイトまでを UTF-8 の文字単位で走査します。未走査部分がある場合は `SCAN_TRUNCATED` を返します。町字の一致が打ち切り位置に達した場合は自治体までの一致にとどめ、町字以降を `residual` に残します。長い建物名などが続いても、走査範囲内で確定した街区・住居番号は維持します。

正引きの JSON 出力例（上の合成データ、全フィールド）。住所・ID・座標はテスト専用です。

```json
{"address_system":"JukyoHyoji","block_num":1,"block_sub":null,"coord":{"lat_e7":356895000,"lon_e7":1396917000},"coord_source":"AbrRsdt","input_byte_len":30,"lg_code":"131041","machiaza_id":"0000001","match_level":"Rsdt","matched_raw":"東京都新宿区試験町1-1","muni_idx":0,"pref_code":13,"residual":"","rsdt_num":1,"rsdt_sub":null,"status":"Resolved","street_prefix":null,"town_idx":0,"warnings":[]}
```

## 全国辞書の選び方

`--profile` で `compact`、`lite`、`standard`（既定）を選びます。Standard の住居版とフル版は入力マニフェストで地番を含めるかどうかで作り分けます。

|用途|構成|Raw MB|L19 MB|正引き P99 µs|逆引き P99 µs|
|---|---|---:|---:|---:|---:|
|配布容量を優先・町字まで|Compact|77.374|15.904|8.2 / 6.1|2.4 / 2.0|
|町字までの検索|Lite|283.4|115.5|3.1 / 2.0|1.8 / 1.1|
|街区・住居番号まで|Standard 住居版|970.9|353.2|4.2 / 2.7|5.1 / 3.8|
|住居表示に加え地番も収録|Standard フル版|6,260.2|1,438.9|4.8 / 3.3|6.5 / 4.5|

全国 47 都道府県、1,898 自治体の実測。MB は十進、L19 は配布用圧縮レベル 19、P99 は未整列 / 整列。正引き 100,000 件、逆引き 51,700 点。実行環境や原典の更新によって値は変わります。住居表示実施区域の地番検索には対応しません（L-04）。フル版の地番原典にも取得時点で 59 本の HTTP 404 がありました。

### Compact

配布サイズを抑える第4の構成です。全国 47 都道府県で Raw 77.374 MB、JGPK v2 のレベル 19 で 15.904 MB です。行政界を含む入力が必要です。合成例は次のとおりです。

```sh
jgeocode build --profile compact eval/fixtures/reverse_dict compact.jagc
jgeocode verify compact.jagc
jgeocode attribution --verify compact.jagc
jgeocode pack compact.jagc compact.jagcp --threads 4 --json
jgeocode unpack compact.jagcp restored.jagc --verify --json
```

`verify` の成功時には `compact boundary_tolerance_m=10 coastline_margin_m=0` が表示されます。`attribution` の JSON には `"profile": "compact"`、`"boundary_tolerance_m": 10`、`"coastline_margin_m": 0` が含まれます。

Lite と同じく町字まで検索し、町字の緯度順索引を使います。境界は自治体間で頂点を同期し、10 m 相当の面積しきい値で簡略化します。これは最大位置誤差の保証ではありません。セル端は E7 を保持し、内部は原則 1e-5 度に量子化します。退化したリングは矩形または元精度で保持します。25 m の海岸マージンが必要な場合は Lite または Standard を選んでください。Compact では海上側の点や極小の島の判定が変わることがあります。極小片上の内部点 3,000 件のうち 143 件が簡略化前の陸地判定を失いました。

## データ原典と利用規約

ソフトウェアのライセンスと各データの利用条件は別です。実際に使う版・地域の配布ページと下記の規約を確認し、必要な同意を済ませてから取得・加工してください。

- **ABR**　デジタル庁 [アドレス・ベース・レジストリ](https://www.digital.go.jp/policies/base_registry_address) と [利用規約](https://www.digital.go.jp/policies/base_registry_address_tos)。地番マスター・地番マスター位置参照の利用は、法務省の登記所備付地図データ利用規約にも同意したものとみなされます。追加条件も確認してください。
- **ISJ**　国土交通省 [位置参照情報](https://nlftp.mlit.go.jp/isj/index.html) と [ダウンロードサービス利用約款](https://nlftp.mlit.go.jp/isj/agreement.html)。使用した大字・町丁目レベル、街区レベルを区別して提供元と加工内容を明記してください。
- **N03**　国土交通省 [国土数値情報・行政区域データ（2026年版）](https://nlftp.mlit.go.jp/ksj/gml/datalist/KsjTmplt-N03-2026.html) と [サイト利用規約](https://nlftp.mlit.go.jp/ksj/other/agreement.html)。この版の使用許諾条件は [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。利用版の原典表示・承認情報を確認し、簡略化やマージン生成等の変更を記録してください。

辞書や加工成果物を公開するときは `jgeocode attribution --verify <file.jagc>` の出典表記に従い、各規約が求めるデータ名・提供者・版・URL・利用条件・加工内容・加工主体を表示してください。このコマンドは辞書に保存された `source` を JSON で表示します。規約への適合を自動判定したり、入力にない出典を補ったりはしません。構築前に `source.json` の `name`、`snapshot`、`url`、`license`、`processing` と分割原典の `files` を整え、境界を含む全原典の表示が揃っているか出力を点検してください。

## 辞書の作成

合成入力での動作確認から都道府県別・全国辞書の構築まで、[再現ビルドガイド](docs/build-guide.md) に手順をまとめています。

### 結合済み形式（従来互換）

`build` の入力ディレクトリには [mini_dict](eval/fixtures/mini_dict/) と同じ UTF-8 の結合済み CSV と出典 JSON を置く。

- `abr.csv` は住居番号ごとに 1 行、住居番号のない街区・地番は 1 行。街区符号・地番の枝番は `branch` に入れる。緯度・経度は 1 度を 10,000,000 とする整数の組で、両列が空なら座標なし。
- 住居表示の正引きでは、`1-2` が街区 1 の住居番号 2 と枝付き街区 1-2 の両方に一致すると、前者を優先し `BLOCK_INTERPRETATION_CONFLICT` を返す。前者が街区止まりなら後者を採用し、`1-2-3` の 3 を住居番号として検索する。`1番2号` と `1-2番3号` で明示的に区別できる。部屋番号（例：`101号室`）は残余に保持する。
- `stem` と `chome` は丁目付きの町字で併記する。`aliases` は縦棒区切りで、丁目付きなら語幹、その他は町字の別名を指定する。
- `source.json` に名称・基準日・URL・ライセンス・加工内容を記録する。`sha256` がある場合は CSV の生バイト列と照合する。辞書と同じディレクトリに `build_audit.json` が出力される。

### ABR と ISJ の分割 CSV

[合成マニフェスト](eval/fixtures/abr_isj_sample/source.json) は検証用。実データでは出典・ライセンス・加工内容を差し替える。ZIP はあらかじめ展開し、展開後の CSV ごとに `files` の項目を作る。

- `file` は入力ディレクトリ内の相対パス。別地域の CSV を同じ `kind` で複数登録できる。`encoding` は UTF-8（既定、BOM 可）または Shift_JIS（CP932）。
- `url` は HTTPS の配布元 URL、`snapshot` は YYYYMMDD の整数。ABR は全体の基準日と同日、ISJ はそれ以前または同日。`sha256` は改行や BOM も含むファイル全体の16進ダイジェスト。オフラインで URL の形式、日付、ハッシュを検査する。URL の到達性やマニフェストの真正性は検査しない。
- 必須の `mt_city`、`mt_town` に加え、`mt_rsdtdsp_blk`、`mt_rsdtdsp_rsdt`、`mt_parcel` と、自治体以外の各 `_pos` を受け付ける。位置は十進度の `rep_lat` と `rep_lon` を使う。ID 列は先頭ゼロを維持する。投影座標からの変換は行わない。
- [国交省の位置参照情報](https://nlftp.mlit.go.jp/isj/data.html) は `isj_town` と `isj_block`。市区町村コードのない街区行では、都道府県名と市区町村名から自治体が一意に決まることを要求する。削除履歴を除外し、町字名・街区番号等の一致が一意な欠損だけを補完する。住所体系が町字と異なる行、非数値地番、3段目のある地番は採用せず集計する。
- `margin_km` はマニフェスト直下の非負数で既定は 5。ISJ 補完の距離判定に使う。境界がない場合は市域の検査を行わない。`build_with_validator` に `SpatialValidator` を渡せる。

```sh
cargo build --release -p jgeocode-cli
target/release/jgeocode build eval/fixtures/abr_isj_sample sample.jagc
target/release/jgeocode verify sample.jagc
target/release/jgeocode forward --json sample.jagc "例示市中央区朝町1丁目8-1"
target/release/jgeocode bench --json sample.jagc
target/release/jgeocode bench --verify sample.jagc addresses.txt
```

ビルド中は OS の一時ディレクトリに自治体別の中間ファイルを作る。ID 結合用の表は自治体ごとに破棄する。CLI は列データを一時退避し、辞書と隔離ログをストリーミング出力する。同じ出力先の `build_audit.json` と分割 CSV 用の `quarantine_coords.jsonl` は毎回上書きする。`stats.abr_missing` は補完前の欠損数、`missing_coords` は補完後の欠損数。`isj_collisions` は衝突によりスキップした ISJ 行数、`expansion_over_limit` は展開が16キーを超えた町字数。監査のために数え、検索候補を切り捨てない。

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
- 分割 CSV では ABR と ISJ の座標を原陸地と海側マージンで検査し、辺上と頂点上も受け付ける。境界ファイルは CSV のハッシュ検査対象外。出典や加工内容は `source.json` に含める。
- `coastal_margin_m` をマニフェスト直下に指定できる（既定25、0で無効）。陸地マスクを引いた外側だけを別レイヤに格納する。水域の区別には境界形状を使い、湖沼等の穴も水域とする。原陸地の重複は未定地、自治体コード昇順の順で判定し、重複した組数を `spatial.overlapping_municipality_pairs` に記録する。生成時のバッファは局所平面近似で、密な外環では膨張処理を二段階に分け、中間形状だけを簡略化する。海峡の等距離線は重複域の周囲を半径の2倍まで切り出し、距離差を三角形上で適応分割した近似。検索は E7 整数グリッドと半開区間の内外判定を使う。
- 既定の探索半径は500 m。範囲内に点がなければ自治体のみを返し、`--strict-radius` では OutOfRadius を返す。距離は GRS80 の局所曲率による近似値。競合は MatchLevel の大きい順（号、街区、町字）、同じ階層なら行 ID の小さい順に解決する。海上マージンを使いたくないときは `--no-coastal-margin` を指定する。
- Lite は街区・住居・座標差分のオーバーフロー列・逆引き点・R-Tree を省略し、境界を簡略化する。逆引きでは自治体内の町字代表点を緯度順索引で検索し、正引きでは町字に続く番地や建物名を原文のまま residual に残す。逆引きのエラーを区別するには `try_reverse` を使う。互換 API の `reverse` は辞書読取エラーを Unsupported にする。
- 逆引きベンチの任意入力は UTF-8、ヘッダなしの1行1組 `緯度,経度`。省略時は合成3地点を使用する。座標のパースとソートは計測外。判定例は [reverse_golden.jsonl](eval/datasets/reverse_golden.jsonl) に収録している。

## 利用上の注意

### CLI オプションと終了コード

引数の一覧は `jgeocode --help` または各コマンドの `--help` で確認できる。`--` 以降は位置引数として扱うため、`jgeocode forward mini.jagc -- --help` は文字列 `--help` を検索する。未知のコマンドは `--version` や `-V` を付けても終了コード 1 になる。以下は共通ヘルプの用法。

```text
jgeocode — オフライン日本住所検索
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
-h, --help, help   -V, --version
```

- 終了コード 0 は処理成功。未一致や曖昧、海上、検索半径外、逆引きの `InvalidInput` も結果として返す。自動処理では `status` も確認する。
- 終了コード 1 は引数・数値解析・ファイル操作・検証等のエラー。標準エラーに理由を出力する。初回と更新時は `verify` または対応コマンドの `--verify` で本文ハッシュと構造を検証する。
- 値付きオプションは空白区切りと `--level=9` 形式の両方に対応。逆引きベンチの入力は住所の代わりに緯度・経度の組を使う。

`forward` の通常表示は従来の Rust 形式。`--json` は status、warnings、input_byte_len と結果を出力し、自治体コード・町字 ID は先頭ゼロを保持する文字列にする。曖昧時は全候補数と順位付き候補を返す。先頭候補も確定扱いにしない。実在する無丁目町字がない語幹単独入力は自治体止まりとし、語幹を残余に保持する。未一致の後続区切りや空白は matched_raw と residual の間に残る場合がある。

### Rust ライブラリ

`jgeocode-core` は既定で `mmap` と `reverse` を有効にする。`--no-default-features` では呼び出し側が用意したバイト列から正引きできる。

v0.1.0 から移行する場合は、[Rust API の変更と移行方法](CHANGELOG.md#changed--breaking-changes-rust-library-api)を確認してください。v0.2.0 では `GeocodeStatus::Ambiguous` が `AmbiguousDetail` を直接保持し、`candidates` は最大 16 件の `ArrayVec` です。旧版の `Box` や `Vec` を明示して構築する Rust コードでは型の変更が必要です。総候補数、順位と CLI JSON の形式は従来どおりです。ヒープを使わない分、結果型のスタック使用量は増えます。

Compact の Raw v2 は `TrieTownFC`（19）に自治体別の 32 キー単位の前方圧縮列を格納します。段階 A 正規化と原文位置の対応は従来と共通です。全前方一致の列挙はバケットをまたぎます。町字の欠損座標を省略し、混合セルの番号はビットマスクと累積件数から復元します。Raw v2 は `open` でもキーや境界の構造を検査します。v0.1.0 リーダーでは開けません。

従来の Double-Array Trie のルートは check = 0、空きノードは u32::MAX。CSR のオフセットは空の子範囲を許すため非減少、各親の範囲内の検索キーは狭義増加とする。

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

## CLI と実データの設定

- Quickstart の合成例では正引きの `coord` と逆引きの `matched_coord` を整数の `{"lat_e7":356895000,"lon_e7":1396917000}` で返す。単位は 10⁻⁷ 度。
- 数値をパースできない場合や未知のオプションは終了コード 1。逆引きで NaN、無限大の緯度・経度、負の探索距離は終了コード 0 で `InvalidInput` を返す。緯度が 20 度以上 46 度未満、経度が 122 度以上 154 度未満の範囲を外れる有限座標は `SeaOrOutside` になる。`--max-distance-m=500` と末尾の `--help` も使用できる。
- bench の `status_counts` は入力1巡分。CLI の既定 feature は reverse。逆引きベンチは機能無効時に `FeatureDisabled`、非対応辞書で `Unsupported` を表示し終了コード 1 を返す。
- source.json の `mask_outside_municipalities: true` は収録外自治体を海岸マージンから差し引き、検索対象から除く。`omit_conflicting_parcel_ids: true` は属性が矛盾する地番 ID を全行除外し、監査 stats の omitted_parcel_ids と omitted_parcel_rows に記録する。両設定とも既定値は false。処理別の経過時間は環境変数 JGEOCODE_TIMINGS=1 で標準エラーに出力する。

## 辞書の圧縮と復元

```sh
jgeocode pack demo.jagc demo.jagcp --level 9 --threads 4 --json
jgeocode unpack demo.jagcp restored.jagc --threads 4 --verify --json
```

Compact には自動で JGPK v2 を使います。既定レベルは 19、指定可能な値は 3・9・19 です。各セクションを独立した Zstd フレームに格納します。境界は異なる自治体間のアークだけを共有し、町字キーは表示名参照と残差から戻します。復元時には親セクションの CRC を検査してから参照を解決し、Raw 全体の SHA-256 を照合してからファイルを確定します。v2 の実装上限は Raw・パッケージ・前処理後の合計がそれぞれ 192 MiB、各セクションとその前処理後が 96 MiB、境界が 60 万セル・800 万頂点です。

従来の 3 構成で使う配布用の JGPK v1 は 4 MiB ごとに独立した Zstd フレームを格納する。圧縮レベルは 3・9（既定）・19、並列度は 1〜8。展開時は宣言サイズと CRC、元の XXH3 と SHA-256 を照合し、成功後に出力を公開する。`--verify` はさらに辞書構造を検査する。信頼できる配布元のハッシュは別途確認すること。CLI のビルドには zstd-sys 用の C コンパイラも必要。core は引き続き Raw の .jagc を直接参照する。

Lite の Raw v1 任意セクション `TownLatIndex`（18）は自治体別の u32 オフセットと、緯度・経度・町字 ID 順の自治体内行番号（通常 u16、町字が 65,536 件を超える自治体があれば u32）を持つ。索引なしの旧 Lite は全走査で読める。既存の境界簡略化・25 m 海岸マージンは維持した。

### 全国辞書の圧縮・展開性能

[計測条件と詳細](eval/baselines/perf_baseline.json) は release ビルドの値。サイズは十進 MB。展開速度は SHA-256 照合を含み、追加の辞書構造検証を除く。

|辞書|L9 MB|L19 MB|L19 展開 MB/s|
|---|---:|---:|---:|
|Compact|17.30|15.90|77.2|
|Lite|146.79|115.54|500.4|
|Standard 住居|410.27|353.20|458.9|
|Standard フル|1624.17|1438.94|429.6|

Lite の索引は 401,714 B。51,700 点で未整列 P99 は 26.2 → 1.8 µs。半径 500 m、5 km、無制限の計 155,100 比較で線形走査との差は 0 件。

## 座標の監査と補完

自治体境界の検証時は市域外の ABR 座標を監査し、ISJ の照合先から外す。原典の座標自体は既定で保持する。`source.json` に `"quarantine_outside_abr_coords": true` を指定すると欠損扱いにして隔離する。フル版の市域外は町字 31、街区 71、地番 228,083、住居 100,291 行。

ISJ 補完ではまず市域外を隔離する。次に同一町字の市域内 ABR 子座標か代表点があれば、そのいずれかから既定 5 km 以内に限る。両方がない場合だけ、市域内の補完候補の緯度・経度別中央値を使う。偶数件は中央 2 値の平均を E7 整数へ切り捨てる。1 件だけの場合はその点自身が中央値となるため、独立した裏付けはない。

フル版での補完は 3,883,614 件。うち代表点のみ 2,391,523 件、ABR 基準なし 236,938 件をそれぞれ `isj_supplements_town_rep_only`、`isj_supplements_no_abr_ref` に分離した。隔離は初回の 239,163 件から 2,225 件となった。中央値からの距離超過は `isj_median_distance` と記録する。

## CLI アーカイブの確認

[リリースワークフロー](.github/workflows/release.yml) は v0.2.1 の GitHub Releases 向けに、Linux x86_64（`x86_64-unknown-linux-gnu`、`.tar.gz`）、Windows x86_64（`x86_64-pc-windows-msvc`、`.zip`）、macOS ARM64（`aarch64-apple-darwin`、`.tar.gz`）の CLI と両ライセンスをまとめます。配布アーカイブの SHA-256 を `SHA256SUMS.txt` の該当行と比較してください。Linux では `sha256sum`、macOS では `shasum -a 256`、Windows では PowerShell の `Get-FileHash -Algorithm SHA256` を利用できます。

macOS ARM64 版は Developer ID による署名・公証を行っていません。配布元を確認し、SHA-256 が一致した場合に限り、ブラウザから取得した実行ファイルが Gatekeeper にブロックされた際は、展開先で `xattr -d com.apple.quarantine ./jgeocode` を実行できます。

Intel Mac（`x86_64-apple-darwin`）やその他の環境では Rust 1.85.1 以上と C コンパイラを用意し、ソースのルートで `cargo build --release -p jgeocode-cli` を実行してください。

手動実行は `release-assets` の生成までです。ワークスペースの版と一致する `v*` タグの push 時のみ、テストと辞書検証の後に変更履歴を抜粋した GitHub Release のドラフトを作成します。辞書・原典・テスト出力はアーカイブに含めません。
