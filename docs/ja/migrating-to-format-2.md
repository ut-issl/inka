# 形式 2 への移行

inka が読む形式は、形式 2 だけになった([English](https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-2/))。
`inka.toml` で形式 1 を指定したプロジェクトは、次のエラーで拒否され、それ以外は何も読まれない。

```text
format 1 is no longer read: write `format = 2` in inka.toml, write `supporters:` where the argument says
`children:`, and make the records again under `records/` with `inka review`; …
```

このページでは、形式 1 のプロジェクトの移し方と、すでに形式 2 だったプロジェクトにとって変わることを示す。

## 形式 1 のプロジェクト

次の順で行う。`inka review` はマニフェストを読むので、マニフェストが形式 2 を指定し、ほかのバージョンの inka を指定しなくなってからで
ないと動かない。

1. **マニフェストがバージョンを指定していれば、更新する。**
   `[project] inka-version` で古いリリースを指定したマニフェストは、ほかの何かを読む前に、そのことで拒否される。
   エラーは `the project uses inka <old>, and this is inka <new>: …` となる。
   このキーを、動かす inka のバージョン、つまり `inka --version` が表示するものに書き換える。
   キーがないマニフェストは変えなくてよい。
2. **形式を指定する。**
   `inka.toml` の `[project]` に `format = 2` と書く。
   キーがないマニフェストも形式 2 だが、指定しておけば、プロジェクトが何を前提にしているかが分かる。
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
   そのハッシュは v1 のレイアウトのもので、形式 2 は計算しないので、引き継ぐことはできない。
   `inka review --as <reviewer>` で、`records/` の下にレコードを作り直す。walk はレビューの順に、すべての対象を示す。
   コマンドラインで与える判断は、形式 2 のフラグを使う。

   | 形式 1 | 形式 2 |
   | --- | --- |
   | `<node> --approve` | pro 側なら `<node> --accept`、con 側なら `<node> --resolved` |
   | `<node> --decline --comment <text>` | `<node> --hold --comment <text>`。終えるのは `--release <hold> --comment <text>` |
   | `--key-id <id>` | なし。コマンドラインで作るレコードには署名がない |

6. **`approvals/` を片付ける。**
   inka はこのディレクトリを読まず、言及もしない。
   削除してもよいし、形式 1 で承認されたものの履歴として残してもよい。どちらでも git の履歴には残る。

まだ移していないプロジェクトでも、`[project] inka-version` でバージョンを指定していれば、そのバージョンの inka でそのまま使える。
そのバージョンは形式 1 を読むからである。

## そのほかに変わったこと

これらは、すでに形式 2 だったプロジェクトも含め、すべてのプロジェクトに当てはまる。

- **`inka init`** は `format = 2` を書く。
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

レコードそのものは変わらない。このリリースより前に作った形式 2 のレコードは、これまでどおりに読まれる。
フィールド `approver` も名前を変えない。

## 関連

- [確定仕様](design/spec.md): 形式 2 のハッシュ、レコード、数え方。
- [コマンドライン](design/cli.md): `inka review` とそのフラグ。
- リポジトリの `tests/fixtures/review-loop`: レビューを一度回したプロジェクトと、`inka eval` がそれについて示すもの。
