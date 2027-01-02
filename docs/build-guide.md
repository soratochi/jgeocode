# 住所辞書の再現ビルドガイド

## はじめに

対象は jgeocode v0.2.1。まず合成データで **1 自治体・2 町字** の辞書を作り、圧縮、復元、正引き、逆引きまで確認します。次に同じ構成で 1 都道府県を試し、全国へ広げます。原典ごとに利用条件と出典表示の要件が異なるため、リリースには辞書も原典も同梱しません。

町字までの検索には **compact** がおすすめです。地番原典は不要で、全国でもビルド時のピークは約 1.6 GB、圧縮後は約 15.9 MB です。境界を 10 m 設定で簡略化・量子化し、海岸線の 25 m マージンを省きます。沿岸の判定には注意してください。検索には展開済みの `.jagc` を使います。

|構成|入力の目安|ピーク GB|Raw MB|L19 MB|
|---|---|---:|---:|---:|
|compact|町字・代表点・境界、必要に応じ ISJ|1.614|77.374|15.904|
|Lite|同上、海岸線マージンあり|1.594|283.368|115.537|
|Standard 住居版|上記に街区・住居と位置参照を追加|1.745|970.922|353.200|
|Standard フル版|さらに地番と位置参照を追加|3.221|6,260.195|1,438.939|

[全国実測値](../eval/baselines/perf_baseline.json)を十進単位で丸めました。ピークはプロセスの Working Set で、必要な物理メモリの総量ではありません。原典、作業用ディスク、OS の一時領域、出力先にも空きを確保します。compact の全国実測では住居版相当の CSV も読み込み、出力は町字までに絞っています。最小入力では同じサイズやハッシュにはなりません。

## Step 1　CLI の準備

[GitHub Releases](https://github.com/soratochi/jgeocode/releases/tag/v0.2.1) から OS に合うアーカイブと `SHA256SUMS.txt` を取得します。以下のうち使う環境の行を実行し、同名の行のハッシュと一致してから展開します。

```sh
# Linux x86_64
sha256sum jgeocode-v0.2.1-x86_64-unknown-linux-gnu.tar.gz
# macOS で同じアーカイブを検算する場合
shasum -a 256 jgeocode-v0.2.1-x86_64-unknown-linux-gnu.tar.gz
```

```powershell
Get-FileHash -Algorithm SHA256 jgeocode-v0.2.1-x86_64-pc-windows-msvc.zip
```

v0.2.1 の配布バイナリは Linux・Windows の x86_64 用です。macOS などでは Rust 1.85.1 以上と C コンパイラを用意し、v0.2.1 のソースのルートで次を実行します。

```sh
cargo build --release -p jgeocode-cli --locked
```

以降の `jgeocode` を展開した実行ファイルまたは `target/release/jgeocode`（Windows は `jgeocode.exe`）のパスに読み替えます。`jgeocode --version` の出力は `jgeocode 0.2.1` です。合成例には Python 3.11 以上の標準ライブラリ、実データには ZIP 等の展開ツールと必要に応じて GDAL を使います。全国版は 64 bit 環境で作業してください。

## Step 2　公式原典の入手と規約確認

合成例だけならダウンロード不要です。実データでは取得前に利用する版の条件を確認し、必要な同意を済ませます。データ名・提供者・基準日・取得 URL・規約・加工内容と加工主体を控えてください。

|原典|最初の 1 都道府県で用意するもの|用途と確認先|
|---|---|---|
|デジタル庁 [ABR](https://www.digital.go.jp/policies/base_registry_address)|市区町村・町字マスター、町字マスター位置参照|住所と代表点。[利用規約](https://www.digital.go.jp/policies/base_registry_address_tos)を確認。地番を使う場合は登記所備付地図データ利用規約も確認|
|国土交通省 [位置参照情報（ISJ）](https://nlftp.mlit.go.jp/isj/data.html)|大字・町丁目レベル。街区を扱うなら街区レベルも取得|欠損座標の補完用で任意。[利用約款](https://nlftp.mlit.go.jp/isj/agreement.html)と使用レベルを確認|
|国土交通省 [行政区域（N03）](https://nlftp.mlit.go.jp/ksj/gml/datalist/KsjTmplt-N03-2026.html)|対象地域を覆う行政区域ポリゴン|compact の必須境界。[利用規約](https://nlftp.mlit.go.jp/ksj/other/agreement.html)と当該版の許諾・出典・加工表示を確認|

[デジタル庁の変更案内](https://www.digital.go.jp/policies/base_registry_address/csv-format-change)では 2027 年 1 月に町字 CSV の変更を予定しています。新しい配布物は解凍後にヘッダを照合し、旧形式用の v0.2.1 でそのまま読めると仮定しないでください。

## Step 3　入力ディレクトリの整形と配置

### 合成例を作る

空の作業ディレクトリで以下を UTF-8 の `sample.py` として保存し、`python sample.py` を実行します。以下の手順では同じ作業ディレクトリを使います。実在の自治体コードを使いますが、町字・境界はテスト専用です。

```text
source-data/
  mt_city.csv
  mt_town.csv
  mt_town_pos.csv
  isj_town.csv
  boundary.geojson
  source.json          ← Step 4 で生成
```

```python
from pathlib import Path
root = Path("source-data")
root.mkdir(exist_ok=False)
data = {
    "mt_city.csv": """lg_code,pref,city,ward
131041,東京都,新宿区,
""",
    "mt_town.csv": """lg_code,machiaza_id,oaza_cho,chome,koaza,rsdt_addr_flg
131041,0000001,試験町,,,1
131041,0000002,見本町,,,0
""",
    "mt_town_pos.csv": """lg_code,machiaza_id,rep_lat,rep_lon
131041,0000001,35.6895,139.6917
""",
    "isj_town.csv": """市区町村コード,大字町丁目名,緯度,経度
13104,見本町,35.692,139.696
""",
    "boundary.geojson": """{"type":"FeatureCollection","features":[
      {"type":"Feature","properties":{"N03_007":"13104"},
       "geometry":{"type":"Polygon","coordinates":[[
         [139.68,35.68],[139.70,35.68],[139.70,35.70],
         [139.68,35.70],[139.68,35.68]]]}}]}
"""
}
for name, text in data.items():
    (root / name).write_bytes(text.encode("utf-8"))
```

### 実データに置き換える

合成例とは別の作業ディレクトリで、展開済み CSV を配置します。分割方式では **ファイル名の自動探索はありません**。`source.json` の `files` に各 CSV を一度ずつ登録し、`kind` で種別を指定します。例えば `mt_town/13.csv` のような下位階層も使えます。自治体マスターは対象県の行に絞り、政令市の区を含めます。全国版では全自治体を一度だけ用意し、各県の同種 CSV を別エントリにします。

CSV はカンマ区切り、先頭行は列名。UTF-8（BOM 可）か CP932、LF・CRLF に対応します。列の順序は自由、追加列は可、重複列は不可です。列名の前後に空白を付けず、各行の列数を揃えます。ID の先頭ゼロを表計算ソフトで落とさないでください。

|`kind`|必須ヘッダ（列名）|
|---|---|
|`mt_city`（必須）|`lg_code,pref,city,ward`|
|`mt_town`（必須）|`lg_code,machiaza_id,oaza_cho,chome,koaza,rsdt_addr_flg`|
|`mt_town_pos`|`lg_code,machiaza_id,rep_lat,rep_lon`|
|`isj_town`|`市区町村コード,大字町丁目名,緯度,経度`|
|`isj_block`|`都道府県名,市区町村名,大字・町丁目名,街区符号・地番,緯度,経度,住居表示フラグ`|

- `lg_code` と市区町村コードは ASCII 数字 5 桁（検査桁を補完）または検査桁付き 6 桁。`pref`・`city` は空でない文字列。`county` は任意、区のない自治体も `ward` 列は空欄で残します。
- `machiaza_id` は ASCII 数字 7 桁。町字名は大字・丁目・小字の文字列を連結し、町字なしの場合だけ `0000000` と空の名称を使います。`rsdt_addr_flg` と住居表示フラグは `1`（住居表示）または `0`（地番）。任意の `efct_date`・`ablt_date` は年月日で、基準日より後に有効になる行、基準日までに廃止された行は除外されます。
- 位置は緯度・経度の十進度。空欄、非有限値、両方ゼロは欠損です。投影座標は事前に変換します。ISJ 街区の `大字・丁目名` も受理しますが、別名との併記は不可です。市区町村コードのない街区行は都道府県名と市区町村名から一意に特定できる必要があります。`小字・通称名` はあれば連結し、更新前・更新後履歴フラグのいずれかが `3` なら除外します。

### N03 を境界に変換する

入力直下の `boundary.geojson` は UTF-8・BOM なしの FeatureCollection にします。GeoJSON 版が条件を満たしていればそのまま配置できます。例として、座標系が正しく定義された Shapefile 一式を展開し、次のように変換します。`N03.shp` は実ファイル名に置き換えます。

```sh
ogr2ogr -f GeoJSON -t_srs EPSG:4326 -select N03_007 source-data/boundary.geojson N03.shp
```

- 各 Feature の `properties.lg_code` が優先され、キーがなければ `N03_007` を使います。5 桁の先頭ゼロを守るため文字列を推奨します。null、空文字、`undetermined`、末尾が 000 の 5 桁はコード 0 扱いです。
- `geometry.type` は Polygon または MultiPolygon。位置は **[経度, 緯度]**（経度 122～154、緯度 20～46）を先頭とする 2 成分以上の有限数値の配列です。標高などの追加成分も数値が必須ですが、形状には経度・緯度だけを使います。CLI は CRS を変換しません。
- 外環・穴とも閉合点を含めて 4 点以上とし、E7 丸め前の先頭と末尾は成分数と全成分の値を一致させます。丸め後も異なる頂点が 3 点以上必要です。外環は穴を除いて単独で評価し、丸めと自己交差処理の後に面積がゼロなら拒否します。自己交差しても面が残る外環は受け付けます。違反時は `build` が終了コード 1 で終了し、辞書を生成しません。
- E7 丸め後に全頂点が一直線上に並ぶ外環は、傾きにかかわらず拒否します。面積のある穴は外環の内側に収めてください。外環との点接触は許可しますが、辺の共有、外環の横断、穴による陸地の全面消失は拒否します。
- 1 県のときは対応する県の境界を使うか、全国境界と `mask_outside_municipalities: true` を組み合わせます。複数ファイルを文字列連結せず、全国版も 1 つの FeatureCollection にまとめます。境界は `files` に含めません。

## Step 4　出典と検証用の source.json

### 合成例のテンプレート

以下をそのまま `source-data/source.json` に UTF-8 で保存します。Step 3 のスクリプトが書いた LF・BOM なしの CSV 専用です。例示 URL はオフライン試験用で、実データには使いません。

```json
{
  "name": "合成住所・境界の動作確認",
  "url": "https://example.invalid/sample",
  "snapshot": 20260101,
  "license": "合成例のみ",
  "processing": "架空の町字と矩形を作成",
  "files": [
    {"kind":"mt_city","file":"mt_city.csv","url":"https://example.invalid/sample","snapshot":20260101,"encoding":"utf-8","sha256":"bb1bc1d5abc73286e8b9e08a1144e1a25d21ff5911723a0bed39dc4294a59cf6"},
    {"kind":"mt_town","file":"mt_town.csv","url":"https://example.invalid/sample","snapshot":20260101,"encoding":"utf-8","sha256":"5eda6867e549240cf57a25bf998768a7ef50126677bc002d4fa10427168ebe97"},
    {"kind":"mt_town_pos","file":"mt_town_pos.csv","url":"https://example.invalid/sample","snapshot":20260101,"encoding":"utf-8","sha256":"1e7f9261b84627014be862c33e659539a8796462607287c7f07af71bef167842"},
    {"kind":"isj_town","file":"isj_town.csv","url":"https://example.invalid/sample","snapshot":20260101,"encoding":"utf-8","sha256":"656f9a4a6382c0f74daeb20d4ca10f15197a73f9abb7b36100790f84c3bd6f7f"}
  ]
}
```

### 分割入力の仕様

`source.json` は UTF-8 の JSON オブジェクトです。先頭の UTF-8 BOM は許容されます。未知の項目も出典に残り得るので、非公開情報は含めないでください。

|直下のキー|型・必須性|意味|
|---|---|---|
|`name`、`license`、`processing`|各文字列・必須、空文字不可|データ名、適用規約、加工内容・加工主体。N03 の版・出典 URL も記録|
|`url`|文字列・必須|代表の配布ページ。分割入力では下記の HTTPS 形式|
|`snapshot`|整数・必須|ABR 基準日。実在する日付 YYYYMMDD|
|`files`|オブジェクトの配列・分割方式では必須|`mt_city`、`mt_town` を各 1 件以上。省略すると結合済み方式に切り替わる|
|`isj_fiscal_year`、`poly_fiscal_year`|各 u16 整数・任意、既定 0|ISJ と行政区域の年度。例 2025、2026|
|`margin_km`|非負数・任意、既定 5|ISJ 補完の照合距離。境界外は別途隔離|
|`coastal_margin_m`|非負数・任意、既定 25|入力境界のマージン。compact も入力検証後に配布用境界からマージンを省く|
|`mask_outside_municipalities`|真偽値・既定 false|収録外自治体の陸地をマージンから除外|
|`prefer_residential`|真偽値・既定 false|同じ町字 ID・名称で体系だけが異なるとき住居表示を優先|
|`omit_ambiguous_positions`|真偽値・既定 false|街区・住居の同一 ID で位置が競合したとき座標を欠損扱いにする|
|`omit_conflicting_parcel_ids`|真偽値・既定 false|地番マスターの同一 ID で属性が競合したとき該当 ID を除外|
|`quarantine_outside_abr_coords`|真偽値・既定 false|市域外の ABR 座標を監査に加えて隔離する|

全国実測の compact は `prefer_residential`、`omit_ambiguous_positions`、`omit_conflicting_parcel_ids` を true にしました。初回は既定の厳格な判定で矛盾行を確認し、採用した方針を記録します。プロファイル選択は CLI で行います。

ISJ は既存座標を上書きせず、一意に対応する欠損だけを補います。境界検査で市域外なら隔離し、市域内の ABR 子座標または町字代表点との距離を検査します。有効な ABR 基準がない場合は、同一町字の市域内 ISJ 候補から緯度・経度の中央値を求めて照合します。入力する街区や位置参照の違いが町字の補完にも影響します。

|`files[]` のキー|型・制約|
|---|---|
|`kind`|必須文字列。Step 3 または付録の種別と完全一致|
|`file`|必須文字列。入力ルート内の相対パス。通常のパス要素だけを使い、絶対パス・親参照・同じ実ファイルの二重登録を避ける。拡張子 csv は大文字小文字不問|
|`url`|必須文字列。直下と同じく `https://` で始まり、ホストは英数字とハイフンからなる空でない要素をドットで連結。空白・ポート指定不可。到達性は検査しない|
|`snapshot`|必須整数 YYYYMMDD。ABR は直下と同日、ISJ は同日以前|
|`encoding`|任意文字列。省略・空文字・`utf-8` は UTF-8、`shift_jis`・`cp932` は Shift_JIS 系。大小文字不問|
|`sha256`|必須文字列。展開後の CSV 全バイトの SHA-256、16 進 64 桁、大小文字不問。BOM・改行も含む|

### 実データのマニフェストを生成する

単体のハッシュは以下で確認できます。ZIP のハッシュとは異なります。

```sh
sha256sum source-data/mt_town.csv       # Linux
shasum -a 256 source-data/mt_town.csv   # macOS
```

```powershell
Get-FileHash -Algorithm SHA256 source-data/mt_town.csv
```

複数県の場合は `source-data/mt_city/all.csv`、`source-data/mt_town/13.csv`、`source-data/mt_town_pos/13.csv`、`source-data/isj_town/13.csv` のように種別ごとにまとめます。県別ファイルは同じ階層に追加します。以下の `settings.json` と `manifest.py` は作業ディレクトリ直下に保存します。`inputs` はこのスクリプト専用です。実際の取得元、基準日、文字コード、規約、加工記録に置き換え、使わない種別は削除します。

```json
{
  "name": "ABR・ISJ・N03 を加工した町字辞書",
  "url": "https://www.digital.go.jp/policies/base_registry_address",
  "snapshot": 20261229,
  "license": "各原典の規約名・版・URL に置換",
  "processing": "N03 の版・URL、変換内容、簡略化、加工主体に置換",
  "isj_fiscal_year": 2025,
  "poly_fiscal_year": 2026,
  "inputs": {
    "mt_city": {"url":"https://www.digital.go.jp/policies/base_registry_address","snapshot":20261229},
    "mt_town": {"url":"https://www.digital.go.jp/policies/base_registry_address","snapshot":20261229},
    "mt_town_pos": {"url":"https://www.digital.go.jp/policies/base_registry_address","snapshot":20261229},
    "isj_town": {"url":"https://nlftp.mlit.go.jp/isj/data.html","snapshot":20250630,"encoding":"cp932"}
  }
}
```

```python
from pathlib import Path
import hashlib, json

root = Path("source-data")
settings = json.loads(Path("settings.json").read_text(encoding="utf-8"))
sources = settings.pop("inputs")
settings["files"] = []
for kind, spec in sorted(sources.items()):
    paths = sorted((root / kind).glob("*.csv"))
    if not paths:
        raise ValueError(f"CSV がありません: {kind}")
    for path in paths:
        with path.open("rb") as f:
            sha = hashlib.file_digest(f, "sha256").hexdigest()
        settings["files"].append(dict(spec, kind=kind,
            file=path.relative_to(root).as_posix(), sha256=sha))
(root / "source.json").write_text(
    json.dumps(settings, ensure_ascii=False, indent=2), encoding="utf-8")
```

`python manifest.py` は種別直下の小文字 `.csv` を名前順に列挙し、`source-data/source.json` を上書きします。種別内で基準日・URL・文字コードが異なる場合は各エントリを個別に調整します。境界ファイルのハッシュは別途保存してください。CSV と違い、境界の原本ハッシュは自動照合されません。

## Step 5　compact のビルド・検証・圧縮・検索

作業ディレクトリに空の `out` を `mkdir out` で作ります。ビルドの並列度は Rayon の環境変数で設定します。未指定時は Rayon の既定に従います。例は 1 スレッドです。

```sh
export RAYON_NUM_THREADS=1
```

```powershell
$env:RAYON_NUM_THREADS = '1'
```

### ビルドと出典確認

```sh
jgeocode build --profile compact source-data out/compact.jagc
jgeocode verify out/compact.jagc
jgeocode attribution --verify out/compact.jagc
```

合成例の最初の 2 コマンドの出力です。ハッシュはマニフェストの内容や配列順が変わると変わります。

```text
out/compact.jagc (758084 bytes)
OK a83680e523d6f42b compact boundary_tolerance_m=10 coastline_margin_m=0
```

`build` は一時ファイルを検証してから出力します。`verify` の 16 桁は辞書内容の XXH3 値です。`attribution --verify` は辞書のハッシュ・構造を検証し、メタデータの `source` 全体を整形 JSON で表示します。compact では両コマンドともメタデータ直下と `source` の `profile` が `compact`、`source.boundary_tolerance_m` が 10、`source.coastline_margin_m` が 0 であることを検査します。ビルダーは `source.coastal_margin_m` も 0 にします。

出典の `files` は入力時の記録です。`--verify` で原典 CSV の再読込、URL の照会、利用許諾の判定は行いません。公開前に各原典の表示要件と加工記録を人手でも照合してください。

### 監査ファイルの読み方

`out/build_audit.json` と、分割入力の `out/quarantine_coords.jsonl` は **辞書と同じ親ディレクトリ** に固定名で出ます。辞書ごとに出力ディレクトリを分けてください。

分割入力では、監査記録の `quarantine_owner` に出力ファイル名（親ディレクトリを除く UTF-8）、辞書、隔離ログの SHA-256 をそれぞれ `filename_sha256`、`dictionary_sha256`、`log_sha256` として記録します。上書き時はこの 3 件を照合し、一致すれば分割入力では隔離ログを更新し、単一入力では古い隔離ログを取り除きます。

旧版の隔離ログに照合情報がない場合や、出力名の変更・ファイルの欠落・内容の不一致で照合できない場合は、終了コード 1 で既存出力を保護します。旧ファイルを残したまま、空の別ディレクトリを用意してビルドしてください。

`build` は辞書と対象ログを一時ファイル（`.part`）に書き、辞書を検証します。旧ログを `.jgeocode-build-backup/` に退避し、新ログを配置してから最後に辞書を置換します。ログの出力先には通常ファイルを使ってください。書き込みや置換に失敗すると終了コード 1 を返し、新規辞書は残さず、既存辞書を維持してログを元に戻します。

複数ファイルの置換は一括ではありません。回収処理は終了コード 0 を確認してから開始してください。強制終了や復元失敗で一時ファイル・退避先・新旧ログが残った場合は回収を止め、辞書とログの対応を確認し、不明なら別ディレクトリで再ビルドしてください。退避先が残っている間は次の置換を拒否します。成功後の退避先削除だけが失敗した場合は警告を出し、新しい辞書とログを維持します。

|監査キー|合成例または確認点|
|---|---|
|`profile`、`total_bytes`、`smoke.verified`|compact、758084、true|
|`source`、`stats.municipalities`、`stats.towns`|登録した出典、1 自治体、2 町字|
|`stats.abr_missing`、`stats.isj_supplements`、`stats.missing_coords`|補完前の欠損 1、補完 1、残り 0|
|`stats.isj_supplements_no_abr_ref`|市域内の ABR 基準がなく ISJ 中央値で受理した件数。例では 1。候補 1 件だと独立した位置検証にはならない|
|`stats.isj_collisions`、`stats.quarantined`、`stats.quarantine_reasons`|照合競合、隔離件数、理由別集計。隔離ログの `file`・`line`・`reason` で入力を特定|
|`spatial.polygon_checked`、`spatial.unknown_lg_codes`|境界検証の有無と不明コードを点検|
|`spatial.compact`|`degenerate_retained` は退化保持リング、`precision_fallback_cells` は原精度退避セル、`small_fragment_losses` は極小片の評価点脱落数|

決定論性の確認には `out2` を作り、同じ入力のまま上の環境変数を 2 に変え、次を実行します。両辞書の SHA-256 を Step 4 の方法で比較します。実データでは `JGEOCODE_TIMINGS=1` を設定するとビルドの区間時間が標準エラーに出ます。

```sh
jgeocode build --profile compact source-data out2/compact.jagc
```

### 圧縮・復元

```sh
jgeocode pack --level 19 --threads 2 --json out/compact.jagc out/compact.jagcp
jgeocode unpack --verify --threads 2 --json out/compact.jagcp out/restored.jagc
```

`pack` は Raw v2 の compact に JGPK v2（既定レベル 19）、他の Raw v1 に JGPK v1（既定 9）を選びます。`--level` は 3、9、19 のみ。両コマンドの `--threads` は 1～8、既定は利用可能な並列数と 6 の小さい方（取得失敗時 1）。`--json` では `raw_bytes`、`packed_bytes`、`elapsed_s`、`sha256` などを出力します。

`unpack` は常に元の Raw SHA-256 を照合し、`--verify` で辞書構造も検証します。合成例で `out/compact.jagc`、`out2/compact.jagc`、`out/restored.jagc` の SHA-256 はいずれも `4940c57cc68aec62b1c43d1545d3f62d245a7b61959eacbc87071573dbe0c42d` です。

### 正引きと逆引き

```sh
jgeocode forward --json out/restored.jagc 東京都新宿区試験町
jgeocode reverse --json out/restored.jagc 35.6895 139.6917
```

正引きの結果です。実際の `--json` は 1 行です。住所を `東京都新宿区見本町` に変えると `coord_source` は `IsjSupplement` になります。

```json
{
  "address_system": "JukyoHyoji",
  "block_num": null,
  "block_sub": null,
  "coord": {
    "lat_e7": 356895000,
    "lon_e7": 1396917000
  },
  "coord_source": "AbrTown",
  "input_byte_len": 27,
  "lg_code": "131041",
  "machiaza_id": "0000001",
  "match_level": "Town",
  "matched_raw": "東京都新宿区試験町",
  "muni_idx": 0,
  "pref_code": 13,
  "residual": "",
  "rsdt_num": null,
  "rsdt_sub": null,
  "status": "Resolved",
  "street_prefix": null,
  "town_idx": 0,
  "warnings": []
}
```

逆引きは **緯度、経度** の順です。町字までの辞書なので、compact でも `LITE_PROFILE_TOWN_ONLY` が付きます。

```json
{
  "block_num": null,
  "block_sub": null,
  "coord_source": "AbrTown",
  "distance_m": 0,
  "lg_code": "131041",
  "machiaza_id": "0000001",
  "match_level": "Town",
  "matched_coord": {
    "lat_e7": 356895000,
    "lon_e7": 1396917000
  },
  "muni_idx": 0,
  "pref_code": 13,
  "rsdt_num": null,
  "rsdt_sub": null,
  "status": "Resolved",
  "town_idx": 0,
  "warnings": [
    "LITE_PROFILE_TOWN_ONLY"
  ]
}
```

両コマンドとも `--verify` で完全検証を追加できます。逆引きは `--max-distance-m 500` が既定。半径内に点がなければ既定では自治体だけを返し、`--strict-radius` では `OutOfRadius` を返します。`--no-coastal-margin` では海岸線マージンを使わず判定します。`--json` を省けば人向けの表示になります。

## 付録　Lite と Standard への拡張

実データに切り替えたら、まず 1 県の `stats.municipalities`、`stats.towns` と数件の既知の住所を確認します。全国化は同じ基準日の対象 CSV と全国境界に差し替え、マニフェストを再生成して Step 5 を繰り返します。実データでの検索には収録地域内の住所・座標を使います。

- **Lite** はビルド指定を `--profile lite` に変えます。compact と同じく町字までで、`boundary.geojson` が必須です。
- **Standard** は `--profile standard`（省略時も同じ）。境界がなければ正引き専用です。住居版・フル版の違いは登録する原典で決まり、専用のプロファイル名はありません。
- **住居版** は下表の街区・住居を、**フル版** はさらに地番を追加します。各種別の CSV を置き、Step 4 の `inputs` に `mt_town` と同じ書式で種別ごとの URL・基準日を追加します。位置がなければ該当する位置参照は省略できます。住居表示区域の地番検索には対応しません。容量とメモリは冒頭の表を参照してください。

|追加の `kind`|必須ヘッダ|
|---|---|
|`mt_rsdtdsp_blk`|`lg_code,machiaza_id,blk_id,blk_num`|
|`mt_rsdtdsp_blk_pos`|`lg_code,machiaza_id,blk_id,rep_lat,rep_lon`|
|`mt_rsdtdsp_rsdt`|`lg_code,machiaza_id,blk_id,rsdt_id,rsdt_num`|
|`mt_rsdtdsp_rsdt_pos`|`lg_code,machiaza_id,blk_id,rsdt_id,rep_lat,rep_lon`|
|`mt_parcel`|`lg_code,machiaza_id,prc_id,prc_num1`|
|`mt_parcel_pos`|`lg_code,machiaza_id,prc_id,rep_lat,rep_lon`|

`blk_id`・`rsdt_id`・`prc_id` は空でない文字列。任意の `rsdt2_id` は住居の照合キーなのでマスターと位置参照で揃えます。番号は本番 u32・枝番 u16 の数値で、本番と枝番のハイフン表記も読み取ります。`rsdt_num2`・`prc_num2` は任意の枝番です。住居番号は本番 1,048,575、枝番 4,095 まで。非数値地番や `prc_num3` が空でない行は対象外です。[分割入力例](../eval/fixtures/abr_isj_sample/)には境界がないので、まず Standard の正引きで試せます。

### 結合済みの互換入力

`source.json` に `files` がない場合だけ、直下の `abr.csv` を読みます。[逆引き合成例](../eval/fixtures/reverse_dict/)の列を使います。`name`・`url`・`license`・`processing` は空でない文字列、`snapshot` は u32 整数です。分割方式の URL・暦日チェックはありません。直下の `sha256` は任意で、文字列なら CSV の小文字 16 進値と比較し、出典には計算値を保存します。

```csv
lg_code,pref,county,city,ward,machiaza_id,town,stem,chome,aliases,jukyo,block,branch,rsdt,rsdt_sub,lat_e7,lon_e7,block_lat,block_lon,rsdt_lat,rsdt_lon
```

名称は文字列、別名は縦棒区切り、`jukyo` は true/false。`lg_code`・`machiaza_id`・`block`・`rsdt` は u32、`branch`・`chome`・`rsdt_sub` は u16。丁目は語幹とセット、住居番号とその枝番はなければ空欄にします。末尾 6 列は緯度・経度の組で E7 の i32 整数、欠損時は両方を空にします。

## トラブルシューティング

処理成功は終了コード 0、引数・入出力・検証エラーは 1。検索の曖昧・未解決・海上・範囲外・`InvalidInput` は結果なので終了コード 0 です。自動処理では JSON の `status` も確認してください。エラーは標準エラーに `jgeocode:` を付けて表示されます。

各コマンドの `--help` は末尾でも使えます。値付きオプションは `--level 19` と `--level=19` の両方を受け付けます。`build`・`verify`・`attribution` に `--json` は付けません。出力先の親ディレクトリは先に作成してください。

|メッセージまたは症状|確認すること|
|---|---|
|`入力ディレクトリに source.json がありません`|入力ルートを指定し、ファイル名と階層を確認|
|`missing attribution`|出典の必須文字列 4 項目を確認|
|`missing URL, mt_city or mt_town`|直下の HTTPS URL と必須 2 種別を確認|
|`invalid source` / `unknown encoding`|パスの重複、拡張子、基準日、各 URL、文字コード名を確認|
|`invalid headers` / `decoding error`|列名と重複、元の文字コードを確認。Excel 等で先頭ゼロを消していないか確認|
|`SHA-256 mismatch "mt_city.csv"`|取得した版を確認し、改行や BOM を含む配置後のバイト列と照合。原因不明のままハッシュを差し替えない|
|`lite requires boundary.geojson`|compact でもこの表示。入力直下に境界を置く|
|`missing lg_code` / `unsupported geometry`|自治体コードのプロパティと Polygon / MultiPolygon を確認|
|`empty polygon` / `short ring` / `unclosed ring` / `polygon outside Japan grid`|外環・穴の点数と先頭・末尾の一致、経緯度の順序、座標系を確認|
|`unknown option --threads`|build の並列度は `RAYON_NUM_THREADS` で設定|
|`invalid --threads (1..8)` / `invalid --level (3, 9, 19)`|pack・unpack の並列数と pack の圧縮レベルを確認|
|`出力には .jagc ファイルを指定してください`|小文字の拡張子と出力先の親ディレクトリを確認|
|`ContentHashMismatch`|辞書の破損を疑い、信頼できる配布物から再展開するか原典から再構築|
