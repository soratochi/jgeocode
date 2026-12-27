# jgeocode

純 Rust のオフライン日本住所ジオコーダ。Phase 1 ではテスト用の Standard-Raw 辞書で正引きを行う。Rust 1.85 以上、little endian。MIT OR Apache-2.0。

```sh
cargo run -p jgeocode-cli -- build eval/fixtures/mini_dict mini.jagc
cargo run -p jgeocode-cli -- verify mini.jagc
cargo run -p jgeocode-cli -- attribution mini.jagc
cargo run -p jgeocode-cli -- forward mini.jagc "東京都新宿区西新宿2-8-1"
cargo test --workspace
```

サンプルの座標と町字ID、住所の組み合わせはテスト用の合成値。実際の位置判定には使用しない。全国原典の取り込み・ISJ 補完・逆引き空間探索は対象外。

## 辞書の作成

`build` の入力ディレクトリには [mini_dict](eval/fixtures/mini_dict/) と同じ UTF-8 の結合済み CSV と出典 JSON を置く。デジタル庁の個別配布ファイルを直接読み込む機能は含まない。

- `abr.csv` は住居番号ごとに 1 行、住居番号のない街区・地番は 1 行。地番の枝番は `branch` に入れる。緯度・経度は 1 度を 10,000,000 とする整数の組で、両列が空なら座標なし。
- `stem` と `chome` は丁目付きの町字で併記する。`aliases` は縦棒区切りで、丁目付きなら語幹、その他は町字の別名を指定する。
- `source.json` に名称・基準日・URL・ライセンス・加工内容を記録する。`sha256` がある場合は CSV の生バイト列と照合する。辞書と同じディレクトリに `build_audit.json` が出力される。

## 利用上の注意

### Phase 1.1 の CLI

日常の高速実行では `forward` と `attribution` は `Dict::open()` を使う。ヘッダとディレクトリだけを検査するため、本文の破損を検出できず誤った結果が返る場合がある。初回利用時や更新後の破損検証には `jgeocode verify` または `--verify` を使う。これらは `open_verified()` で本文ハッシュと構造を検証し、異常時は終了コード 1 を返す。旧辞書では空白入り行政キーが不足するため再ビルドを推奨する。

```sh
jgeocode forward --verify --json mini.jagc "東京都 新宿区 西新宿 2-8-1"
jgeocode attribution --verify mini.jagc
jgeocode verify mini.jagc
jgeocode reverse mini.jagc 35.69 139.69
```

`forward` の通常表示は従来の Rust 形式。`--json` は status、warnings、input_byte_len と結果を出力し、自治体コード・町字 ID は先頭ゼロを保持する文字列にする。曖昧時は全候補数と順位付き候補を返す。先頭候補も確定扱いにしない。実在する無丁目町字がない語幹単独入力は自治体止まりとし、語幹を残余に保持する。未一致の後続区切りや空白は matched_raw と residual の間に残る場合がある。

監査修正前の試作辞書はルートマーカーと都道府県キーが異なるため、上の build コマンドで再生成する。監査修正後のルートは check = 0、空きノードは u32::MAX。CSR のオフセットは空の子範囲を許すため非減少、各親の範囲内の検索キーは狭義増加とする。

辞書の列読取エラーと通常の住所未一致を区別するには `Dict::try_forward` を使う。互換 API の `geocode` では列読取エラーを `UnresolvedReason::InvalidDictionary` として返す。構造全体の検証は初回の `open_verified` で行う。自治体候補が 32 件を超えた場合は自治体の曖昧結果を返す。町字候補は有効な境界を決定した後で収集し、64 件を超えても候補用バッファを拡張しない。

`Dict::from_bytes` と `Dict::open` はヘッダとディレクトリのみを検査する。外部で生成した辞書の検証には `Dict::open_verified` または CLI の `verify` を使う。8 バイトに整列していない入力は読み込み時に整列済み領域へコピーされる。`mmap` 使用中はファイルを変更・切り詰めないこと。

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
