# 形式 3 への移行

inka が読む形式は、形式 3 だけになった([English](https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/))。
`inka.toml` で形式 2 を指定したプロジェクトは、次のエラーで拒否され、それ以外は何も読まれない。

```text
format 2 is no longer read: remove the line `format` from [project] in inka.toml, move [phases] to a policy
file, remove the old records under `records/`, and review the argument again with `inka review`; see
https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/
```

このページでは、何が変わるか、形式 2 のプロジェクトの移し方、それぞれのエラーの意味、移行のときに git の
履歴との照合がどうなるかを示す。
形式 1 のプロジェクトは、[形式 2 への移行](migrating-to-format-2.md)から始める。

## 変わること

- **論証全体をレビューし直す。**
  形式 3 はレコード v2 を読まない。
  ノードのハッシュはタグを含むようになり、レコードは、それが作られたときのポリシーを指すので、形式 2 の
  レコードを引き継ぐことはできない。
  hold もレコードなので、一緒になくなる。
- **フェーズはポリシーのファイルに移る。**
  `inka.toml` の `[phases]` はエラーになる。
  フェーズは、マニフェストが `[policy]` に書くポリシーのファイルで宣言する。ポリシーは論証と同じように
  レビューする。ポリシーは、部分が受け入れられるまで正式にならず、ポリシーが正式でないあいだ、論証は
  成立しない。
- **`format` キーはなくなる。**
  どのプロジェクトも形式 3 なので、`inka.toml` には形式を書かない。`format = 3` もエラーである。

このリリースが破壊的な変更であるのは、このためである。形式 2 のプロジェクトは、移すまで読み込まれない。
論証は、レビューする人たちが受け入れ直すまで、成立に戻らない。

## 形式 2 のプロジェクト

次の順で行う。
例は、フェーズ `M1` を持ち、レビューする人が `alice` のプロジェクトのものである。

1. **適用されている hold を書き留める。**
   プロジェクトがこれまで使ってきた inka で `inka eval` を実行し、その出力を残しておく。hold は手順 5 で
   レコードと一緒に消える。置いた人が、手順 9 で置き直す。
   一覧は、手順 5 でレコードを消すコミットの時点で取る。移行のブランチが、マージの前に形式 2 のコミットを
   あとから取り込んだときは、取り直す。一覧を書いたあとに置かれた hold はどの一覧にもなく、形式 3 では、
   古いレコードを読んでそれを見つけるものは何もない。
2. **マニフェストがバージョンを指定していれば、更新する。**
   `[project] inka-version` で古いリリースを指定したマニフェストは、ほかの何かを読む前に、そのことで拒否される。
   エラーは `the project uses inka <old>, and this is inka <new>: …` となる。
   このキーを、動かす inka のバージョン、つまり `inka --version` が表示するものに書き換える。
   キーがないマニフェストは変えなくてよい。
3. **`format` を消す。**
   `inka.toml` の `[project]` にある行 `format = 2` を消す。代わりに `format = 3` と書いてはいけない。
4. **フェーズをポリシーのファイルに移す。**
   `inka.toml` から `[phases]` のテーブルを消し、その内容を新しいファイルに書いて、そのファイルを
   `[policy]` に書く。たとえば

   ```toml
   [phases]
   order = ["M1", "M2"]
   current = "M1"
   ```

   であれば、`inka.toml` の隣に置くファイル `project.inkapolicy` は

   ```text
   phases { M1, M2 }

   current M1
   ```

   となり、`inka.toml` には次を足す。

   ```toml
   [policy]
   file = "project.inkapolicy"
   ```

   ファイルの拡張子は `.inkapolicy` にする。`project.inkapolicy` は、`inka init --phases` が付ける名前である。
   フェーズを使ってこなかったプロジェクトは、ポリシーなしにもできる。
   後述「フェーズを持たないプロジェクト」を参照。
5. **古いレコードと保存されたビューを消す。**
   消すのは、すべての `records/<reviewer>.jsonl` と、`records/views/` の下のすべてのファイルである。
   形式 2 のプロジェクトが `records/` の下に持つものは、これですべてである。

   ```console
   git rm -r records
   ```

   git の履歴には残る。`git show <commit>:records/alice.jsonl` で、記録されていたものをいまも表示できる。
6. **`.gitattributes` に、保存されたポリシーのバージョンのための行を足す。**
   プロジェクトのディレクトリにある `.gitattributes` は、`inka init` が 2 行で書いたものである。3 行目を足す。

   ```text
   records/*.jsonl -text
   records/views/** -text
   records/policies/** -text
   ```

   ポリシーを受け入れると、そのテキストが `records/policies/` の下に保存される。git がその改行を変換しては
   ならない。
   このファイルがないプロジェクトは、3 行を書いたファイルを足す。
7. **`inka check` を実行する。**
   通るか、残っているものを示す。
   `defeaters:` を書いているプロジェクトでは、手順 9 まで、defeater のそれぞれで失敗する。それらを登録していた
   hold が、レコードと一緒に消えたからである。

   ```text
   error: defeater `shading` is not registered: no hold names it; start `inka review` to register it
   ```

8. **移行をコミットし、ポリシーを受け入れる。**
   手順 2 から 6 を、ほかのものを含めずに、1 つのコミットにする。
   その次のコミットができるまで、`inka eval` は消えたレコードを報告し、何も評価しない。理由は
   後述「履歴との照合」にある。`inka review` は変わらず動く。

   ポリシーは部分からなり、部分ごとに受け入れる。
   フェーズを宣言するだけのポリシーには、部分が 3 つある。`phases`、`current`、そして部分の一覧である
   `list` である。

   ```console
   inka review --policy --as alice --list
   inka review --policy --as alice phases --accept
   inka review --policy --as alice current --accept
   inka review --policy --as alice list --accept
   ```

   受け入れるたびに `recorded accept of phases, replacing no version in records/alice.jsonl` と表示される。
   3 つ目のあとは、一覧が `the policy is accepted: version sha256:… is formal` と示す。
   `--list` も部分も付けない `inka review --policy --as alice` は、部分を順に示す。最初のバージョンなので、
   はじめに、このポリシーがどのバージョンも置き換えないことの確認を求める。
   `records/` をコミットする。

   部分が残っているあいだ、`inka eval` と `inka review` は、ポリシーが受け入れられていないことと、残っている
   部分を示す。`phases` を受け入れてコミットし、残りの 2 つがまだのとき、`inka eval` は次を表示する。

   ```text
   established 0/9
   the policy is not accepted: its version sha256:7b30…0fd3 is not formal
     under no policy, acceptances are missing of:
       current: no acceptance
       list: no acceptance
   blame:
     fiat:array: no acceptance covers the current content
     …
   ```

   3 つの部分が受け入れられると、ポリシーについての行はなくなり、論証についてのものだけが残る。

   ```text
   established 0/9
   blame:
     fiat:array: no acceptance covers the current content
     …
   ```

   このあとフェーズを進めるときは、ポリシーのファイルの `current` を編集し、同じように受け入れる。
9. **論証をレビューし直す。**
   `inka review --as <reviewer>` か `inka serve --as <reviewer>` のセッションを始める。
   セッションは最初に defeater を登録し、そのあとは `inka check` が通る。

   ```text
   registered fiat:shading from source: recorded a hold on it in records/alice.jsonl
   ```

   続いて walk が、レビューの順に、すべての対象を示す。
   フラグはこれまでと同じである。`<node> --accept`、`<node> --resolved`、`<node> --hold --comment <text>`。
   手順 1 で書き留めた hold のうち、いまも当てはまるものを置き直す。

まだ移していないプロジェクトでも、`[project] inka-version` でバージョンを指定していれば、そのバージョンの inka でそのまま使える。
そのバージョンは形式 2 を読むからである。

## フェーズを持たないプロジェクト

形式 2 のプロジェクトには必ず `[phases]` があったが、論証に `until:` がなければ、フェーズは使われていなかった。
そのようなプロジェクトは、手順 4 で `[phases]` を消し、`[policy]` を書かなくてよい。手順 8 はコミットだけになり、
ほかは同じである。

ポリシーのないプロジェクトには、組み込みの規則が適用される。

- どの対象も、誰か 1 人の受け入れを必要とする。
- 誰でも hold を解除でき、すべての hold を数える。
- フェーズがないので、レコードは `"phase": null` になり、論証の `until:` は `inka check` のエラーになる。

  ```text
  `until: M1` names a phase, and the project has none: the phases are declared by `phases` and `current` in
  the policy
  ```

- `inka review --policy` にはレビューするものがなく、`the project has no policy: there is no part of a policy to
  record on` と答える。

ポリシーは、手順 4 と手順 8 の後半で、あとから足せる。

## エラー

どのエラーも、最後にこのページのアドレスを示す。以下では省く。

- **`inka.toml` の `format = 2`**: このページの冒頭のエラーである。
  その行を消すまで、ほかは何も読まれない(手順 3)。
- **`inka.toml` の `format = 3`**:

  ```text
  `format = 3` is not written: format 3 is the only format, so remove the line `format` from [project] in
  inka.toml; …
  ```

  ほかの点では、プロジェクトがすでに形式 3 であることもある。その行を消す。
- **`inka.toml` の `[phases]`**:

  ```text
  [phases] is no longer read in inka.toml: write `phases { ... }` and `current ...` in a policy file, name
  the file under `[policy]` as `file = "..."`, remove [phases], and accept the parts of the policy with
  `inka review --policy`: a policy is not formal until its parts are accepted, and the argument is not
  established while its policy is not formal; …
  ```

  手順 4 と、それに続く手順 8 のことである。
- **レコード v2 の行**。レコードを読むすべてのコマンドが報告する。

  ```text
  error: ./records/alice.jsonl:1: malformed record: a record v2 is not read: format 3 reads no record v2, so
  remove the old records and stored views under `records/` and review the argument again with `inka review`; …
  ```

  その行は壊れていない。形式 2 のレコードである。
  示されるのは、そのような行の最初の 1 つだけである。レコードのファイルと保存されたビューを、まとめて消す
  (手順 5)。
- **形式 2 の保存されたビュー**。`inka check` が、ファイルごとに 1 回報告する。

  ```text
  error: ./records/views/2f73…06a3.json: is a stored view of format 2, which only a record v2 names: remove
  it with the old records under `records/`; …
  ```

  形式 3 の保存されたビューは、ノードが持っていたタグを持つが、このビューは持たない。
  読まれるレコードの中に、これを指すものはない(手順 5)。

## 履歴との照合

`inka eval` は、レコードを git の履歴と照合する。親コミットにあるレコードの行や保存されたビューがなくなって
いると、評価は止まる。
移行のコミットはそのすべてを消すが、このコミットのための特別な扱いはない。
そのため、照合はこの 1 つのステップで、1 度だけ失敗する。

- **作業ツリーでは**、移行をコミットする前、`inka eval` が行とビューを 1 つずつ示す。

  ```text
  error: ./records/alice.jsonl: line 1 of HEAD is missing from the working tree
  error: ./records/views/2f73…06a3.json: the stored view of HEAD is removed or changed in the working tree
  ```

- **移行のコミットでは**、それが HEAD であるあいだ、同じ行が `of parent commit 413af6c is missing from HEAD and
  from the working tree` となる。
  `inka check` と `inka review` は履歴と照合しないので、動く。
- **次のコミットでは**、たとえばポリシーの受け入れを足すコミットでは、`inka eval` はまた動く。照合が見るのは
  HEAD の親から HEAD までのステップであり、移行はその前にあるからである。
- **範囲に対しては**、`inka eval --since <commit>` が、指定したコミットより後のすべてのコミットを検査する。
  移行のコミットを含む範囲は失敗し、行ごとに `… is missing from commit bab5192` と示す。
  範囲は移行のコミットから始める。

  ```console
  inka eval --since <移行のコミット>
  ```

`inka eval --since <プルリクエストのベース>` を実行する CI は、移行のプルリクエストで失敗する。マージの方法には
よらない。範囲に移行のコミットがあり、マージ結果には、ベースにあるものがないからである。
そのプルリクエストに問題があるわけではない。
プルリクエストの中身を移行とそれに伴うものだけにして、そのことを前提に人が差分を読み、ホスティングサービスが
管理者に許している方法で、検査が失敗したままマージする。
CI から検査を外してはいけない。それより後のプルリクエストは、どれも移行を含むベースから始まるので、
これまでどおりに通る。

検査は、消えた行のところで、ほかを読む前に止まる。そのため、移行のプルリクエストでは、移行と一緒に足した
レコードを何も検査せず、`--online` を付けていても発行者に何も問い合わせない。ポリシーの受け入れと論証の
レビューし直しは、移行より後のプルリクエストに回す。そうすれば、いつもどおりに検査を通る。同じプルリクエストに
入れるときは、マージの前に、そのブランチで `inka eval --since <移行のコミット>` を実行する。レコードに署名が
あるなら `--online` を付ける。

プルリクエストを squash やマージコミットで 1 つのコミットにしてマージすると、そのコミットが移行になる。
次のコミットが入るまで、そのブランチの `inka eval` は消えた行を報告する。

## 新しくできること

どれも、移行には必要ない。

- **ロールとタグによる規則。** ポリシーには、ノードが誰の受け入れを必要とするかを書ける。たとえば
  `accept structure * #power { require: any(2) and role(power-lead) }` である。
- **`only: signed`** は、署名のないレコードを数えない。**`id(github:583231)`** は、ロールのメンバーを
  アカウントで指し、名前が変わっても影響を受けない。`inka policy accounts` が、名前をアカウントに書き換える。
- **`inka serve` のポリシーのページ**は、`inka review --policy` が示すものを示し、それが書くレコードを書く。

すべて[ポリシー言語](design/policy-language.md)にある。

## 関連

- [ポリシー言語](design/policy-language.md): ファイル、規則、ポリシーのレビュー。
- [確定仕様](design/spec.md): ハッシュ、レコード、プロジェクト構成、履歴との照合。
- [コマンドライン](design/cli.md): `inka review --policy`、`inka eval --since` とその出力。
- [形式 2 への移行](migrating-to-format-2.md): 形式 1 のプロジェクトが、先に論証で変えること。
