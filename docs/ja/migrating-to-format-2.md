# 形式 2 への移行

> **形式 2 も、もう読まれない。**
> 形式は[形式 3](migrating-to-format-3.md) だけであり、形式 1 のプロジェクトは一度に形式 3 へ移す。
> このページが論証について述べていることは、いまも当てはまる。`children:` を `supporters:` にすること(手順 3)と、
> defeater の登録(手順 4)である。
> マニフェスト、フェーズ、ポリシー、レコードは、[形式 3 への移行](migrating-to-format-3.md)のとおりにする。
> `format = 2` と書いてはいけない。エラーになる。

このページは、inka が読む形式が形式 2 だけになったときに書かれた
([English](https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/))。
`inka.toml` で形式 1 を指定したプロジェクトは、次のエラーで拒否され、それ以外は何も読まれない。

```text
format 1 is no longer read: write `supporters:` where the argument says `children:` (see
https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/), remove the line `format` from [project] in
inka.toml, move [phases] to a policy file, remove the old records under `approvals/` and `records/`, and review
the argument again with `inka review`; see https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/
```

このページでは、形式 1 のプロジェクトの移し方と、形式 1 がなくなったときに、すでに形式 2 だったプロジェクトに
とって変わったことを示す。

## 形式 1 のプロジェクト

次の順で行う。`inka review` はマニフェストを読むので、マニフェストが形式も、ほかのバージョンの inka も指定しなくなってからで
ないと動かない。

1. **マニフェストがバージョンを指定していれば、更新する。**
   `[project] inka-version` で古いリリースを指定したマニフェストは、ほかの何かを読む前に、そのことで拒否される。
   エラーは `the project uses inka <old>, and this is inka <new>: …` となる。
   このキーを、動かす inka のバージョン、つまり `inka --version` が表示するものに書き換える。
   キーがないマニフェストは変えなくてよい。
2. **形式を消し、フェーズを移す。**
   `inka.toml` の `[project]` にある行 `format = 1` を消す。代わりにほかの形式を書いてはいけない。
   `[phases]` は、[形式 3 への移行](migrating-to-format-3.md)の「形式 2 のプロジェクト」の手順 4 と 6 のとおりに、
   ポリシーのファイルに移すか、消す。
3. **リストの名前を変える。**
   `argument/` の下のすべての `*.inka` で、`children:` を `supporters:` に書き換える。
   `children:` はいまは構文エラーなので、`inka fmt` では直せない。プロパティ名の置換で直せる。
   そのあと `inka check` が通るか、残っているものを示す。
4. **defeater があれば登録する。**
   すでに `defeaters:` を書いているプロジェクトでは、最初の `inka review --as <reviewer>` か
   `inka serve --as <reviewer>` のセッションがそれらを登録する。
   それまでは、`inka check` がそれぞれで失敗する。
5. **レビューし直す。**
   `approvals/` の下の形式 1 のレコードは読まれない。
   そのハッシュは v1 のレイアウトのもので、inka は計算しないので、引き継ぐことはできない。
   移行をコミットし、プロジェクトにポリシーがあれば、先にそれを受け入れる
   ([形式 3 への移行](migrating-to-format-3.md)の「形式 2 のプロジェクト」の手順 8)。
   そのあと `inka review --as <reviewer>` で、`records/` の下にレコードを作り直す。walk はレビューの順に、
   すべての対象を示す。
   コマンドラインで与える判断は、次のフラグを使う。

   | 形式 1 | いま |
   | --- | --- |
   | `<node> --approve` | pro 側なら `<node> --accept`、con 側なら `<node> --resolved` |
   | `<node> --decline --comment <text>` | `<node> --hold --comment <text>`。終えるのは `--release <hold> --comment <text>` |
   | `--key-id <id>` | なし。コマンドラインで作るレコードには署名がない |

6. **`approvals/` を片付ける。**
   inka はこのディレクトリを読まない。
   削除してもよいし、形式 1 で承認されたものの履歴として残してもよい。どちらでも git の履歴には残る。

まだ移していないプロジェクトでも、`[project] inka-version` でバージョンを指定していれば、そのバージョンの inka でそのまま使える。
そのバージョンは形式 1 を読むからである。

## そのほかに変わったこと

これらは、形式 1 をなくしたリリースで、すでに形式 2 だったプロジェクトも含め、すべてのプロジェクトに起きた変更である。

- **`inka init`** は、当時は `format = 2` を書いた。いまは `format` キーを書かない。
- **形式 2 が試験的だという警告**はなくなった。
- **フラグ** `--approve`、`--decline`、`--key-id` は `inka review` から、`--key-id` は `inka serve` からなくなった。
  `--as` は `<REVIEWER>` を受け取る。
- **言葉。** 形式 2 のプロジェクトで approval と呼んでいたもの(accept と resolved)は、*受け入れ*(acceptance)と呼ぶ。
  出力もそう言う。

  | これまで | いま |
  | --- | --- |
  | `no approval covers the current content` | `no acceptance covers the current content` |
  | `approvals are stale: {X} approved an earlier version` | `changed since accepted: {X} accepted an earlier version` |
  | `approvals no longer count: …` | `acceptances no longer count: …` |
  | `unapproved`、`approved by others` | `not accepted`、`accepted by others` |
  | `Changed since you approved it` | `Changed since you accepted it` |

- **JSON。** `inka eval --json` と、`inka serve` が送るページは、同じ言葉を使う。

  | これまで | いま |
  | --- | --- |
  | cause `missing_approval` | `missing_acceptance` |
  | cause `stale_approval`(`approvers` 付き) | `changed_since_accepted`(`by` 付き) |
  | state `unapproved` | `not_accepted` |
  | state `stale`(`approvers` 付き) | `changed_since_accepted`(`by` 付き) |
  | state `approved_by_others`(`approvers` 付き) | `accepted_by_others`(`by` 付き) |
  | ノードのフィールド `approved_before`、`changed_since_approved` | `accepted_before`、`changed_since_accepted` |
  | 判断のラベル `approve`、`decline` | 立場に応じて `accept` か `resolved`、そして `hold` |

  形式 2 にあって形式 1 になかったページのフィールドは、いまは常にある。
  `declined` という状態・群・原因はなく、セッションに `key_id` はない。

そのリリースでは、レコードそのものは変わらなかった。
形式 3 はそれらを読まない。[形式 3 への移行](migrating-to-format-3.md)を参照。

## 関連

- [形式 3 への移行](migrating-to-format-3.md): 移行の残りの部分。
- [確定仕様](design/spec.md): ハッシュ、レコード、数え方。
- [コマンドライン](design/cli.md): `inka review` とそのフラグ。
- リポジトリの `tests/fixtures/review-loop`: レビューを一度回したプロジェクトと、`inka eval` がそれについて示すもの。
