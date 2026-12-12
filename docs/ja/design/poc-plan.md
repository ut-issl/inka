# inka — PoC 実装方針

テスト証拠は[テスト証拠の契約](test-evidence.md)に従う。証拠jsonの生成と配送はソースレポジトリ側とcapsulaの責務であり、inkaは取り込んだ証拠を評価する。

一人で inka のシステムを端から端まで体験できる最小の実装。
英語版(正): [English](https://www.space.t.u-tokyo.ac.jp/inka/design/poc-plan/)

**実装済み。** PoC はフォーマット 1 の上に作られ、フォーマット 2 がそれを置き換えた(#406。#432 で唯一の形式に
なった)。このページは PoC をフォーマット 2 の用語で記し、フォーマット 1 が異なっていた点を経緯として述べる。
現在の設計は[仕様](spec.md)と[コマンドライン](cli.md)にある。

## ゴール

次のループが dogfood プロジェクト(`tests/fixtures/dogfood`)に対して回ること:

1. 論証を書く → `inka check` が通る
2. 自分で `inka review` で受け入れる → `inka eval` が clean になる
3. 契約(description または値)を編集する → 影響を受けた受け入れだけが数えられなくなり、
   changed since accepted として blame に出る
4. 受け入れ直す → clean に戻る
5. **本物の CI bind が1本 established になる**: `hash_vectors_replay` は、凍結した
   ハッシュの golden vector を再生するテストを指し、その evidence は Rust アダプタが
   テストの実行から出力し capsula が届けたものである(#75)。テストの契約本文、test-id、
   必須ケースを変えると bind の受け入れが失効し、同じインターフェースへの新しい結果は、
   実装だけを変えたときのように、受け入れを保ったまま CI が真実性を再判定する。
   計画は当初 `local_view_hash_sound` を proptest ファイルに bind するとしていた。
   その広い主張は fiat のまま残り、bind はその狭い一部である

5 が bind(機械の真実性/人間の妥当性)のコンセプト証明にあたる。

## スコープ

- **読み込み**: 確定構文の lexer + 再帰下降パーサ、`inka.toml`、`argument/` 規約
  (フラット構成のみ — 名前空間解決は外)、description を消費する何よりも前段の
  `{$var}` 展開。
- **`inka check`**: グラフ構築(interning、隣接、トポソート、到達性)と構造診断。
  error があれば非ゼロ終了。
- **ハッシュ**: 正規化+ view_hash 4種(objective / structure / bind / fiat)。
  bind ハッシュは証拠の界面ハッシュ+空の仮定スロット。本物のレコードを書き始める前に最小の
  ゴールデンベクタでレイアウトを凍結。フォーマット 2 は、このハッシュを、局所ビューに直接の
  defeater を含むハッシュ v2 に置き換えた(#411)。
- **レコード**: `sig` を空にしたスキーマ、jsonl の読み書き、署名対象の正規化バイト列関数
  (署名はしない)。フォーマット 1 では `approvals/` の下の v1 レコードだった。フォーマット 2 は
  `records/` の下にレコード v2 を書く(#412)。
- **`inka review`(CLI、TUI なし)**: not accepted、changed since accepted、accepted by others、on hold、
  blocked の5つのグループに分けた対象のキュー、
  `--as <reviewer>` の下での対象ごとの判断。対話処理に加えて単一対象へのフラグによる非対話形を持つ。
  追記専用のレコード書き込み。キューと eval は1つの有効性判定関数を共有する。フォーマット 1 の
  ラベルは approve と decline(コメント必須)の2つだった。フォーマット 2 のラベルは `accept`・
  `resolved`・`hold`・`abstain`・`release`・`dismiss` である(#424)。
- **ポリシー**: 組み込みデフォルトのみ — 全対象 `any(1)`。ポリシー言語なし。異議は止める。
  フォーマット 1 では decline が拒否権を持った。フォーマット 2 では、hold は release が解除するまで
  効力を保つ(#416)。
- **`inka eval`**: established 不動点(各 objective も自身の受け入れを要する)、changed since accepted
  の検出、異議による阻止、宣言されたフェーズ順序に対するノード側 `until:` のハード失効
  (期限後に付けた受け入れもカウントしない)、原因別の blame 出力、clean でなければ
  非ゼロ終了。
- **テスト証拠provider**: `test: "<test-id>"`。ソースレポジトリが実行したテストの証拠jsonをcapsula経由で受け取り、取り込んだ証拠をオフライン評価する。責務分担は[テスト証拠の契約](test-evidence.md)が定義する。

## 明示的にスコープ外

署名とアンカリング / veriq 連携 / ポリシー言語 / TUI / LSP / what-if 評価フラグ /
可視化 / import・バンドル / LLM lint / 名前空間解決 / レビューする人の側の `until:` の効力 /
判断時の diff 表示 / closure ハッシュ。

その後実装済み: LSP(#37)、可視化(#340)、判断時の diff 表示(#406: #413、#425、#429)。

## PoC 自身のテスト

- フィクスチャ: dogfood(ループの対象)と aocs(パーサ/check の負荷試験。export が
  無い限り bind は未確立のままで、それが正しい)。
- 壊しフィクスチャ群で各診断を1回ずつ発火、insta スナップショットで固定。
- ハッシュ: ゴールデンベクタ+プロパティテスト(冪等性/インデント・行末空白・CRLF
  不変/改行と1文字の変更に敏感/structure の supporter 順序不変)。
- シナリオテスト: 受け入れ → 編集 → changed since accepted/値変更 → 参照契約のみ変更/テスト
  ファイル変更 → bind 失効/異議 → established にならない(フォーマット 1 では decline、
  フォーマット 2 では hold)。

## モジュール構成(単一クレート)

```text
src/
  syntax/    // lexer, parser, AST, span
  model/     // グラフ、ID interning
  hash/      // 正規化と view_hash(凍結対象)
  record/    // レコード(凍結対象)
  eval/      // established 不動点・blame・組み込みポリシー
  evidence/  // マニフェストで指定したテスト証跡の読み込み
  cli/       // check / hash / review / eval
tests/
  golden/    // ハッシュ・レコードのベクタ(追記専用)
  fixtures/  // dogfood, aocs, 壊しバリアント
```
