# inka — フォーマット

`inka fmt` と言語サーバのフォーマット要求が出力する `.inka` ファイルの正規レイアウト。
ファイルの意味は[確定仕様](spec.md)が定め、このページはレイアウトだけを定める。
英語版(正): [English](https://www.space.t.u-tokyo.ac.jp/inka/design/formatting/)

## 例

````text
// File comment.

// Comment on the block.
structure pointing_ok #mission #aocs {
    ```
    In steady-state observation mode, the pointing control error is at most {$pointing_accuracy}
    ```
    // Comment on the supporters property.
    supporters:
        // Comment on this supporter.
        attitude_knowledge_ok,
        control_law_ok,
        mass_properties_valid
    defeaters:
        // Comment on this defeater.
        wheel_jitter_exceeds_budget
}

fiat mass_properties_valid {
    ```
    The mass properties used by the control design match the flight model
    ```
    // Awaiting the mass-properties test.
    until: M3
    promote: bind
}

structure single {
    ```
    ...
    ```
    supporters: only_supporter
}

bind control_law_ok {
    ```
    ...
    ```
    test: "tests/control.rs::pointing_error"
    defeaters: gyro_bias_drifts
}
````

## 保証

- **意味を保つ。** フォーマットはどのビューハッシュも変えず、フォーマット後のファイルは
  ソース位置とフェンス内のインデントを除いて同じ構文木にパースされる。
- **冪等。** フォーマット済みのファイルをフォーマットしても何も変わらない。
- **エラーはフォーマットしない。** パースエラーのあるファイルは触らずに報告する。コメントが
  パースエラーの原因になることはない。

## レイアウト

- **ファイル。** UTF-8、改行は LF、行末空白なし、末尾の改行はちょうど1つ。ファイルコメントを
  先頭に置き、空行を1つ挟む。ブロックはソース順のまま、ちょうど1つの空行で区切る。
- **インデント。** 1段あたり空白4つ。タブは使わない。ブロックヘッダとそのコメントは0段、
  ブロックの中身は1段、複数行の `supporters:` や `defeaters:` のリストの要素は2段。
- **ブロックヘッダ。** `<mode> <id> #tag ... {` を空白1つで区切る。タグはソース順のまま。
- **ブロック本体。** description、次に `supporters:` / `test:` / `veriq:`、次に `defeaters:`、
  次に `until:`、次に `promote:`。1行に1プロパティで、`key: value` と書く。ブロック内に空行は
  入れない。
- **以前の名前。** `supporters:` の以前の名前である `children:` は、`supporters:` と書く。
- **description。** フェンスは1段に置く。開きフェンスは長さとインフォ文字列を保ち、閉じフェンスは
  開きフェンスと同じ長さにする。本文は共通の先頭空白インデントを除いたうえで、空でない各行を1段に
  再インデントする。空行は空にする。これによってビューハッシュが変わる場合 — フェンスに複数行の値が
  展開されると起こりうる — と、本文が未定義の値を参照していてビューハッシュを計算できない場合は、
  本文を書かれたままバイト単位で残す。
- **リスト。** `supporters:` と `defeaters:` は同じ形に整える。コメントの無い要素が1つだけなら、
  プロパティと同じ行に書く: `supporters: only_supporter`。それ以外ではプロパティ名を単独行にし、
  各要素を2段の独立した行に書いて行末の `,` で区切る。最後の要素の後に `,` は付けない。
  要素はソース順のまま。
- **コメント。** すべてのコメントは付着先の直前の独立した行に、付着先と同じ段で書く: ブロックへの
  コメントはブロックヘッダの上、プロパティへのコメントはそのプロパティの上、リストの要素への
  コメントはその要素の上、ファイルコメントはファイルの先頭。本文の各行は `// <行>`、空行なら `//` になる。
  したがって行末コメントとぶら下がりコメントは付着先の上に移動する。本文と付着先は変わらない。
- **行幅。** 折り返さない。

## コマンド

- `inka fmt [PATH]` は `PATH`(既定はカレントディレクトリ)のプロジェクトのすべての
  `*.inka` ファイルをその場で書き換える。
- `inka fmt --check [PATH]` は何も書き込まず、変更されるファイルを列挙し、1つでもあれば
  非ゼロで終了する。
- どちらもプロジェクトの manifest と values を読む。フェンスを再インデントしてよいかがそれで
  決まるためで、読み込めなければ何もフォーマットしない。パースエラーのあるファイルは `inka check`
  と同じ形で報告して触らず、他のファイルは通常どおりフォーマット(または列挙)したうえで、非ゼロで
  終了する。
- フォーマット 2 のプロジェクトでは、どちらもレコードのファイルの改行も扱う。対象は、git の履歴と
  バイト単位で比べるファイル(`records/*.jsonl` と `records/views/` 以下のすべてのファイル)である。
  `inka fmt` は、改行(LF)の直前にある CR を取り除き、ほかは何も変えない。LF が続かない CR は残す。
  これは、git の改行変換が checkout で書いた CRLF を、HEAD にある LF に戻すためのものである
  (`spec.md` の「評価の意味論」)。`inka fmt --check` は、そうした CR のあるファイルを、論証ファイルの
  あとに列挙する。書き換えたファイルについて何も出力しないのは、論証ファイルと同じである。
  - 書き込みは、論証ファイルと同じ 1 回の書き込みで、プロジェクトのロックのもと、読んだものが変わって
    いないときだけ行う。読んだあとで追記されたレコードのファイルは上書きしない。
  - git は実行せず、コミットもしない。git が追跡していないファイル、無視しているファイル、コミット
    していない行のあるファイルも、ほかと同じくその場で書き換える。
  - シンボリックリンクはたどる。いくつものパスがたどり着く 1 つのファイルは、ソート順で最初のパスで
    1 度だけ読んで列挙する。`records/views/` 以下のディレクトリも、いくつのリンクがたどり着いても
    1 度だけ一覧する。書き換える 2 つのファイルが 1 つのファイル(論証ファイルへのリンクになっている
    保存されたビューなど)で、内容が違ってしまうときは、両方を示して何も書き込まない。
  - `records/` 以下で種類を調べられないエントリ(一覧はできても中を探索できないディレクトリにある
    もの)があれば、`--check` でも失敗する。読み飛ばしはしない。
  - フォーマット 1 の `approvals/` は履歴と比べないので、触らない。
- 言語サーバは開いている文書に対する `textDocument/formatting` に同じ出力で応答する。
