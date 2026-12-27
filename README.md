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
