# 変更履歴

inka のリリースノートです([English](CHANGELOG.md))。
各 `## v<version>` 節は `CHANGELOG.md` の同じ節の日本語版で，GitHub Release の本文には英語版を使います。
GitHub Release では改行がそのまま残るので，1 文ごとに改行してください。
リリースの手順は [RELEASING.ja.md](RELEASING.ja.md) を参照してください。

## v0.0.12

署名付きのレコードに備え，`argument/` の下のディレクトリから名前空間を作るようにしたリリースです。
inka は，`issuer.inka-project.org` の issuer が発行した証明書で署名されたレコードを検証し，端末にそのような証明書があれば，記録するものに署名します。
`inka auth` ができるまでは，inka 自身で証明書を得る手段がないので，既存のプロジェクトの動作は変わりません。
プロジェクトは，論証ファイルを `argument/` のサブディレクトリに置けるようになり，それが名前空間になります。
このリリースでは，誰がどのフロントエンドで判断したかを示し，Web UI が開いていたものを覚えるようにし，ポリシー言語の構文解析，整形，エディタの支援を始めました。

### 互換性のない変更

- `inka eval --json` と `inka serve` のページでは，判断した人は名前ではなくオブジェクト `{"reviewer", "display_name", "frontend"}` になりました。
  blame の原因 `changed_since_accepted` と `on_hold` の `by`，
  レビューの状態 `changed_since_accepted`，`accepted_by_others`，`on_hold` の `by`，`blocked` の `held_by` が該当します。
  hold は `approver` の代わりに `by` を持ちます。
  名前を読んでいたプログラムは `by.reviewer` を読みます。
- ビュー，ページ，`inka export` の `namespace` は，論証ファイルの stem ではなく，`argument/` の下のディレクトリによる名前空間になりました。ルートのノードでは空です。
  論証ファイルは新しいフィールド `file` にあります。
- 検証できない署名付きのレコードがあるストアは読み込まれません。`inka eval`，`inka review`，`inka serve`，言語サーバーが，ファイルと行を示します。
- VS Code 拡張には VS Code 1.150 以降が必要です。
- `inka-core`: 読み込みの関数，`review::page`，`review::check_store`，`wire::page`，`wire::decide` は `&Issuers` を取ります。
  `Reviewer` はフィールド `issuers` と `device` を持ち，`Record::signature` は `Option<&Signature>` を返します。
  `recording::Operation` に `SignAgain` が，`Refusal` に 2 つのバリアントが加わりました。

### 名前空間

- 論証ファイルを `argument/` のサブディレクトリに置けます。
  `argument/power/eps/wheels.inka` のブロックは名前空間 `power::eps` にあり，id はそれで修飾されます。
- `::` のない参照は，同じ名前空間のブロックを指します。
  名前空間の中からルートのブロックを指すときは `::x` と書きます。
- サブディレクトリのないプロジェクトでは，id も結果も変わらず，レコードも失われません。レコードは種類とハッシュで照合します。
- 言語サーバーは，id に `::` を含むブロックの名前の変更にはまだ対応していません。

### 署名付きのレコード

- 端末に有効な証明書があれば，`inka review` と `inka serve --as` は書くレコードすべてに署名し，`--as` で別のレビューする人を指定することはできません。
  `--as` のない `inka review` と，ループバックのアドレスでの `--as` のない `inka serve` は，まず端末を読みます。
- inka は，同梱する issuer の鍵で，読み込むときに署名付きのレコードを検証します。
  1 つのアカウントの 2 つの鍵は 1 人のレビューする人で，2 つのアカウントの同じ名前は 2 人です。
- `inka review --sign-holds` は，署名のない hold を 1 つずつ示し，端末の証明書で署名し直せるようにします。
- `inka eval --signed-by <fingerprint>` は，ある鍵が署名したレコードを，それを加えたコミットとともに一覧します。
- `issuer/` の下の Cloudflare Worker である issuer が，端末の鍵に証明書を発行します。
  issuer はリリースとは別にデプロイします。

### 誰が判断したか

- `inka eval`，`inka review`，コードレンズ，Web UI は，判断した人を，レコードが作られたフロントエンドとともに示します。
  たとえば `? sato on the command line` や `✓ Iwata Taro <iwata> in inka serve` です。
  レビューする人はフロントエンドごとに 1 回ずつ示され，同じ名前の署名付きのレコードと署名のないレコードは分けて示されます。

### Web UI

- Web UI は，グラフで展開したノード，キャンバスのパンとズーム，サイドバーの検索文字列，書きかけの判断のコメントを，プロジェクトごとに覚えます。
  `inka serve` のページは，これらを保存するときの識別子 `project` を持ちます。
- 2 つの面は検索文字列を共有します。

### ポリシー言語

- プロジェクトのルートの `*.inkapolicy` ファイルを構文解析し，正規形を与え，`inka fmt` で整形します。
  まだポリシーを読むプロジェクトはありません。
- 言語サーバーはポリシーファイルの診断と補完を行い，VS Code はそれを色分けします。

### 設計

- 設計文書に，ポリシー言語と形式 3，形式 3 の用語・図・表，グラフの横の局所ビューから判断を記録する方法を書きました。

## v0.0.11

形式 2 だけを読むようにしたリリースです。
どのプロジェクトも形式 2 として読まれ，形式 1 と `children:` は読まれなくなりました。
形式 1 のプロジェクトは，
このバージョンで読む前に移行が必要です。手順は [形式 2 への移行](https://www.space.t.u-tokyo.ac.jp/inka/ja/migrating-to-format-2/) にあります。
`inka.toml` で `inka-version` を指定したプロジェクトは，そのバージョンで引き続き使えます。
このリリースでは，形式 2 のレビューをブラウザでもできるようにし，レコードを git の履歴と照合し，形式 1 で「承認」と呼んでいたものを「受け入れ」と呼ぶようにしました。

### 互換性のない変更

- `format` キーのないプロジェクトは形式 2 で，`inka init` は `format = 2` を書きます。
  形式 2 が実験的だという警告は出なくなりました。
- `format = 1` はエラーで，プロジェクトは読み込まれません。
  移行するには，`inka.toml` に `format = 2` を書き，論証の `children:` を `supporters:` に書き換えてから，`inka review` で `records/` の下にレコードを作り直します。
  `approvals/` の下のレコードは読まれず，inka はこのディレクトリについて何も言いません。
- `children:` は構文エラーです: `` `children:` is no longer read: write `supporters:` ``。
  `inka fmt` は構文解析できないファイルを書き換えられないので，リストの名前は手で直します。
- `inka review` から `--approve`，`--decline`，`--key-id` を，`inka serve` から `--key-id` を外しました。
  accept は `--accept`，resolved は `--resolved`，hold は `--hold` で記録します。
- inka が出力し，送る内容から「approval」という語をなくしました。accept と resolved は，どちらも受け入れ(acceptance)です。
  - 出力では，`no acceptance covers the current content`，`changed since accepted: X accepted an earlier version`，
    `acceptances no longer count: …` となり，待ち行列のグループは Not accepted，Changed since accepted，Accepted by others になりました。
  - `inka eval --json` とページでは，blame の原因が `missing_acceptance` と `changed_since_accepted`(フィールド `by`)，
    レビューの状態とグループが `not_accepted`，`changed_since_accepted`，`accepted_by_others`(フィールド `by`)，
    ノードのフィールドが `accepted_before` と `changed_since_accepted` になりました。
  - 判断の要求のラベルは形式 2 のもので，pro 側は `accept`，con 側は `resolved`，ほかに `hold` です。
    示した側に合わないラベルは拒否され，何も書かれません。
- ページと判断の応答は，形式 2 の形だけになりました。
  形式 1 で省いていたフィールドは常に送ります。ページの `unregistered`，`uncovered`，`failing_holds`，`deadlines`，ノードの `side` と `holds`，
  ローカルビューの `defeaters`，`recorded` の応答の `records` です。
  declined の状態とグループはなくなりました。
- ブロックされた対象は，ブロックの理由をすべて示します。レビューの状態は `reason` の代わりにリスト `reasons` を持ちます。
- `inka export --json` は，リストを `supporters` と呼びます。
- `inka-core` から形式 1 のコードを取り除きました。v1 のハッシュとレコード，`approvals` モジュール，`review::decide`，v1 のレコードの数え方です。
  `eval::evaluate` と `review::derive_queue` は形式 2 の関数になり，`Reviewer::approvals_dir` は `Reviewer::records_dir` になりました。
  `enum Format` には `V2` だけが残ります。

### レコードと git の履歴

- `inka eval` は，レコードを読む前に git の履歴と照合します。
  HEAD の親コミットが `records/<reviewer>.jsonl` に持つ行はすべて HEAD にあり，HEAD が持つ行はすべて作業ツリーにあり，
  `records/views/` の下の保存されたビューのバイトは変わっていない必要があります。
  欠けた行はそれぞれエラーになり，コマンドは 1 で終わります。
  履歴を読めないときは，理由を警告で示し，評価を続けます。
  `inka eval --json` は `history_check`(`"made"` か `"not made"`)を返します。
- `inka eval --since <commit>` は，`<commit>` より後から HEAD までのすべてのコミットを同じように照合します。CI ではプルリクエストのコミットに対してこれを実行します。
  `--json` を付けると `history_range` も返します。
  README に CI の手順を載せました。
- `inka init` は，git がレコードの改行コードを変換しないようにする `.gitattributes` を書きます。
  `inka fmt` はレコードの改行を LF にそろえ，`inka eval` は見つけた違いが改行コードだけのときにそう伝えます。
- 言語サーバーでの名前の変更は，レコードを書き換えず，受け入れも hold も失いません。テストでこれを確かめるようにしました。

### ブラウザでのレビュー

- `inka serve` は，`inka review` と同じ順で対象をレビューし，状況ごとの言葉を使います。
  全体の結果を不合格にしている hold が最初に来て，それぞれ Release hold，Reattach hold，Abstain を選べます。
  accept と resolved は，対象に有効な hold をすべて扱い終えるまで待ち，hold が残っていないときだけ記録されます。
- ブラウザは，受け入れたあとにノードで何が変わったかを行ごとに示し，release したあとに反論に何が残るかも示します。
- 立場ごとに色を分け，反論への辺は破線で `defeater` のラベルを付け，立っている反論と resolved の反論には，それぞれ語と記号と網かけを付けました。
- Raise defeater，Answer defeater，Turn into defeater をブラウザでも使えます。書き込みは `inka review` と同じです。
  反論の本文は，ローカルビューでの表示どおりにプレビューされます。
- 720 CSS ピクセルより狭い画面では，レビューは 1 列になり，待ち行列は引き出しになり，表示中の手順の操作は画面の下端に残ります。

### hold と bind

- 証拠がまだ取り込まれていない bind も，参照から作ったビューハッシュを持ち，レコードを受けます。
  そうした反論を `fiat` で書く必要はなくなりました。
  hold と abstain を受け，con 側では新しいラベル `dismiss` も受けます。`dismiss` にはコメントが必要で，有効な hold がない間は反論を退けます。
  証拠が取り込まれると bind のハッシュは変わり，証拠の結果で立つか倒れるかが決まります。
- テストの証拠をまったく取り込まないプロジェクトと，
  証拠にテストが含まれないプロジェクトを区別して伝えます: `the project imports no test evidence: nothing provides <test-id>`。
- hold は，それが有効なノードを並べているすべてのノードに及ぶようになりました。
  あるノードが hold と同じ文面を持つようになったときや，文面の変わった hold つきのノードが別のノードの下に移されたときは，レビューのセッションか記録する `inka serve` が，新しい場所に及ぶ hold を書きます。
  hold を置いたときの文面が保存されておらず，どのセッションでも及ばせられない場所は，`inka check` が報告します。

### 修正

- レビューの操作による書き込みは，その操作が自身のビューのために読んだすべてのファイルを条件にするようになりました。
  操作がプロジェクトを確かめた後と前とで内容の違うファイルがあれば，書き込みは止まります。
- Unix では，作業ツリーへの書き込みで置き換えたファイルのグループを保ちます。
  グループを保てないときは，何も書きません。

## v0.0.10

形式 2 を，オプトインとして，コマンドラインで使えるようにしたリリースです。
形式 2 では，反論(`defeaters:`)，立場，release されるまで有効な hold，文面でノードを追うレコードが加わります。
使うには，`inka.toml` に `[project] format = 2` を書きます。
まだ実験的で，inka は読み込みのたびにそう伝えます。
このキーのないプロジェクトは形式 1 で，ハッシュ，承認レコード，`inka serve` が送るページは，1 バイトも変わりません。
形式 2 だけにする切り替えは，あとのリリースで行います。

### 互換性のない変更

- `inka init` は，プロジェクトを作った inka のバージョンを，`[project] inka-version` に書きます。
  バージョンを指定したプロジェクトは，ほかのバージョンの inka では，何も計算せずに拒否されます。
  このキーは省略できます。
  どのバージョンでも読めるようにするには，キーを消します。
- プロジェクトに書き込むコマンドは，プロジェクトのルートに空のファイル `.inka.lock` を残し，削除しません。
  プロジェクトの `.gitignore` に `.inka.lock` を追加してください。
- `inka fmt` は，このロックの下で，判断の記録と同じ確認を通して書きます。
  読んだあとにファイルが変わっていれば何も書き換えず，書き込み権限のないファイルは置き換えなくなりました。
- `inka-core` では，フロントエンドは `review::page` と `review::apply` を通してレビューを扱います。
  読み書きは `storage` モジュール(`Storage`，`WorkingTree`，`InMemory`)を通り，`review::decide` と `review::check_store` はストレージかリーダーを引数に取ります。
  ページの要求(`DecisionRequest`)は `side` を持てるようになり，`target` と `view_hash` は `null` になりえます。

### 論証の言語

- `children:` だったリストの名前は，`supporters:` になりました。
  `children:` は，警告つきで引き続き読めます。
  `inka fmt` が書き換えます。
  どちらの名前でも，ハッシュは同じです。
- `defeaters:` は，そのブロックに反対するノードを並べます。
  どのモードのブロックにも書けます。
  objective から届くノードは，そこに届くリストによって，賛成の立場か反対の立場に置かれます。
  どの objective からも届かないノードには，立場がありません。
  両方の立場から届くノードは，`inka check` のエラーです。
- 言語サーバは，形式 2 のプロジェクトで，各ブロックの立場を `(pro)` か `(con)` のインレイヒントとして表示します。
  id の重複や未定義の参照があっても，確かな立場のヒントは残ります。
- 言語サーバが，Windows で動くようになりました。

### 形式 2(オプトイン，実験的)

- ノードのビューハッシュに，直接の defeater が入ります。
  レコードは `records/` に書かれ，判断したときの局所ビューが `records/views/` に保存されます。
- レコードは，`accept`，`resolved`，`hold`，`abstain`，`release` のいずれかです。
  承認は，ノードの種類と文面で照合します。
  ノードの名前を変えても，承認は保たれます。
- hold は，release がそれを指すまで有効です。
  承認や編集では，終わりません。
  ノードが取り除かれた hold は，それを並べていたノードに移ります。
  行き場を失った hold は，release か reattach されるまで，全体の結果を不合格にします。
- defeater は，倒されるまで，反対しているノードを止めます。
  倒すのは，成立した答えか，bind の場合は失敗している証拠です。
- すべての defeater は，存在した時点から hold を持ちます。
  `inka review` か `inka serve --as` のセッションが，ソースにある hold のない defeater を登録します。
  `inka check` は，未登録の defeater で失敗します。
- テストの証拠が取り込まれていない bind は，反論にも，`defeaters:` の項目にもできません。
  `inka check` が，証拠を届けるか，`fiat` として書くように伝えます。
- 大文字と小文字だけが違う承認者名は，同じ承認者です。

### コマンドラインでの形式 2 のレビュー

- `inka review <node>` は，`--accept`，`--resolved`，`--hold`，`--abstain` を取ります。
  `--abstain --on <hold>`，`--release <hold>`，`--reattach <hold> --to <node>` は，hold に対する操作です。
  hold は，識別子か，その先頭の 8 桁以上で指します。
- 対話のレビューは，各対象の立場を示し，その対象の hold を 1 つずつ扱い，自分が承認した版からの変更を項目ごとに示します。
  `--all` は，判断済みのものも含めて，すべての対象を順に見ます。
- Raise defeater と Answer defeater は，レビューの中から，反論をソースに書き込みます。
  Turn into defeater は，hold から反論を作ります。
- `inka review --list` は，有効な hold をすべて一覧します。
  `inka eval --json` は，それぞれの hold を，置かれたときの文面とともに出力します。
  その文面が保存されていなければ，`null` になります。
- `inka eval` と `inka review` の `--tag <tag>` は，一覧と順路を絞り込みます。
  全体の結果と，`inka eval` の終了コードは，論証の全体のもののままです。
- コマンド，プロンプト，出力は，`docs/ja/design/cli.md` に書いてあります。

### プロジェクトへの書き込み

- 1 つのプロジェクトに書くのは，同時に 1 つの inka だけです。
  読んだときからプロジェクトが変わっていれば，書き込みは拒否されます。
- 複数のファイルの書き込みが失敗したら，書き戻します。
  エラーは，`nothing was written` と伝えるか，戻せなかったものを示します。
- 成功した書き込みは，電源断のあとも残ります。
  ファイルとディレクトリを同期します。
- 対話の `inka review` は，判断のたびにプロジェクトを読み直します。
  セッション中にほかの人が記録したり，編集が入ったりしても，影響はその 1 回の判断にとどまり，セッションは終わりません。
  ただし，編集で検査を通らなくなったときのように，プロジェクトをレビューのために読めなくなった場合は，セッションが終わります。
  形式 2 のプロジェクトのセッションは，編集でプロジェクトが形式 1 になった場合にも終わります。
- 書き込みが保証することと，その限界は，`docs/ja/design/spec.md` の「プロジェクト構成」に書いてあります。

### 修正

- `inka serve` は Content-Security-Policy を送ります。
  Web UI は，論証に由来するテキストを，決して実行しません。
- Web UI で，ノードへの参照をクリックしたあと，誰も指していないプレビューが開くことがなくなりました。
- `inka eval` とレビューのページは，`records/views` に不備があっても読めます。
- Rust のテストを，Linux に加えて，Windows と macOS でも実行するようにしました。

## v0.0.9

レビューキューをレビュー担当者ごとのものにしたリリースです。
ある人の判断によって，ほかの人のキューから対象が消えることはなくなりました。

### 互換性のない変更

- `inka review --as <approver>` と `inka serve --as <approver>` のキューは，その承認者のものになりました。
  ほかの人とプロジェクトを共有している場合，キューは以前より長くなります。
- `inka serve` が送るページに，レビュー状態とキューのグループ `approved_by_others` が加わりました。
  レビュー状態 `declined` は `undecided` を持ちます。
- `inka-core` の `review::derive_queue`，`wire::page`，`wire::snapshot` は，キューを導出する対象のレビュー担当者を引数に取ります。
  `QueueState`，`ReviewState`，`ReviewGroup` にバリアントが 1 つ加わり，それぞれの `Declined` にフィールドが 1 つ加わりました。

### レビュー(`inka review` と `inka serve`)

- ほかの人だけが承認した対象は，自分が現在の内容を承認するまで，approved by others として自分のキューに残ります。
  以前は，1 人が承認した時点で全員のキューから消えていました。
- `inka review --list` と Web UI のサイドバーは，これらの対象を `Approved by others` の下に，承認した人とともに一覧します。
- ほかの人が却下した対象にも，現在の内容に自分の判断を記録するまでは判断を出せます。
  以前は，情報として一覧に出るだけでした。
- 承認しても拒否は解除されません。
  解除には編集か撤回が必要です。
- 読み取り専用の `inka serve` にはレビュー担当者がいないので，キューは以前のままです。
- `inka eval` の結果は変わりません。
- 対象の表示に，直接の子それぞれの状況が加わりました。
  ステータス，blame されている理由，または下にある blame されたノードの数です。
  親はその下の主張より先に出てくることがあり，その理由がこれで分かります。
- 却下された子が structure の場合は，却下した人だけを示し，理由は示しません。
  そのコメントは structure 自身の子についてのものなので，structure 自身の局所ビューで読みます。

## v0.0.8

`inka review` をブラウザで行えるようにし，グラフをカード表示に作り直したリリースです。
`inka serve` は 2 つの面を持つ Web UI を配信します。
レビューキューを辿る面と，論証全体を探索する面です。

### 互換性のない変更

- `inka serve` は `GET /elements.json` に応答しなくなりました。
  cytoscape の `elements` JSON は `inka export` で得ます。
- `inka serve` は `inka check` に通らないプロジェクトでも起動し，診断をページに表示します。
  以前はエラーで終了していました。

### Web UI(`inka serve`)

- レビュー面は，`inka review --list` が出力するキューを対象 1 つずつ辿ります。
- 各対象は局所ビューとして表示します。
  説明文，証拠への参照，直接の子，期限です。
- コメントは，付いている対象と一緒に表示します。
- 説明文は Markdown として描画し，ハッシュ計算の元になるソースは 1 クリックで確認できます。
- `inka serve --as <approver>` で，ブラウザから承認と却下を記録できます。
  `inka review` が書くのと同じレコードです。
- 記録するサーバはループバックアドレスでのみ待ち受け，自分のページからの判断だけを受け付けます。
- 判断は，対象が画面に出ていた内容のままである場合にだけ記録します。
- グラフは，各ノードをモード・id・ステータス・説明文を載せたカードとして表示します。
- グラフは objective とその直接の子が見える状態で開き，カードごとに展開・折りたたみができます。
- 折りたたまれたカードは，下にあるノードの数と，そのうち blame されている数を示します。
- カードをクリックすると，その局所ビューがグラフの横に開きます。
  各ペインの幅はドラッグで変えられます。
- どちらの面にもサイドバーがあり，レビューキューと全ノードを一覧し，id と説明文で検索できます。
- ノードへの参照にホバーすると，そのノードのプレビューを表示します。
- すべてのノードが `inka eval` の評価結果を示し，established なノードの件数を常に表示します。
- どの objective からも到達できないノードは，独立した根として描き，到達不能であることを示します。
- ページは読み込みのたびにプロジェクトを読み直すので，編集や新しい承認はサーバを再起動しなくても反映されます。

### コマンドライン(`inka`)

- `inka review` は対象を葉から上へ並べて辿るので，ある主張を判断する前に，それを支える部分木を見終えられます。

### 開発

- Web UI が受け取るデータは Rust(`inka_core::wire`)で定義し，TypeScript の型はそこから生成します。
- Web UI は実行中の `inka serve` を相手に開発します。
  Vite の開発サーバは fixture から応答しなくなりました。
- `scripts/release.py prepare` はコミットの手前で止まるので，プルリクエストを開く前にリリースノートを書けます。
- CodeRabbit は，プッシュのたびではなく，プルリクエストを開いたときにレビューします。

## v0.0.7

`inka review` の出力を，色とレイアウトの見直しで読みやすくするリリースです。

### コマンドライン(`inka`)

- `inka review --list` がキューを状態ごとの見出しに分けて表示し，見出しに対象の数を載せます。
- 承認または却下した人や，ブロックされている理由を，そろえた 1 列に表示します。
- 対話モードでは，各対象の先頭に端末の幅いっぱいの罫線を引き，そこに位置，`mode:id`，状態を載せます。
- 判断の対象になる説明文を，状態の色の枠で囲み，端末の幅で折り返します。
- 子はツリーとして描き，それぞれを枠で囲んで，上辺に id を載せます。
- 未承認は黄，stale はマゼンタ，却下は赤，ブロックは淡色，記録済みの承認は緑で表示します。
- 状態は必ず文字でも表示するので，色だけに頼る情報はありません。
- 色を付けるかどうかは標準出力で決めるので，`inka review --list | less` には `--color always` を指定しない限りエスケープシーケンスが入りません。

### 開発

- `scripts/release.py prepare` が，リリースを準備するプルリクエストを作成します。

## v0.0.6

値のドット区切りパスを入れ子のテーブルまでたどって解決し，言語サーバに補完を加えるリリースです。

### 値

- `{$instrument.diameter_cm}` が values ファイルの入れ子のテーブルをたどって解決されます。
- 領域ごとにまとめた values ファイルを，平坦にしたコピーを作らずにそのまま使えます。
- values ファイル間の衝突は，これまでどおりトップレベルのキーだけで検査します。
- 識別子の文法に合わない入れ子のキーには，ドット区切りのパスがありません。

### 言語サーバ(`inka-lsp`)

- 言語サーバが `textDocument/completion` に応答します。
- カーソルより前のテキストから補完するので，ファイルがパースできない書きかけの状態でも使えます。
- ブロックの間ではモードのキーワードと，ブロックのモードにまだ足りないプロパティを補完します。
- `children:` のリストではブロック id，`until:` の後ではフェーズ，promote の対象，`{$` の後では値のキーを補完します。
- 値のキーを補完するとき，ドット区切りのパスを 1 語として扱います。

### ドキュメント

- 英語版と日本語版のドキュメントサイトを，`main` から GitHub Pages に公開するようになりました。
- README に `inka export` が書き出すすべてのフィールドを載せました。
- ドキュメントサイトに Formatting，Test Evidence，Web UI のページを載せました。

## v0.0.5

inka 自体には変更がなく，リリースワークフローによるクレートの公開を直すリリースです。

### 配布

- v0.0.4 では公開に失敗したクレートを crates.io に公開するので，`cargo install inka-cli` でもビューアが組み込まれます。
- リリースワークフローの dry run で，crates.io への公開を `cargo publish --dry-run` で予行するようになりました。

## v0.0.4

グラフビューアを `inka` に組み込み，ほかに何もダウンロードせずに `inka serve` を使えるようにするリリースです。

### コマンドライン(`inka`)

- `inka serve` はバイナリに組み込まれたグラフビューアを配信するので，`--assets` は不要になりました。
- `--assets <DIR>` は，ビューア自体の開発のために，引き続きディスク上のビューアのバンドルを配信します。
- `cargo install inka-cli` でインストールした `inka` にもビューアが組み込まれます。

### 配布

- web ビューアのバンドル `inka-web-<version>.tar.gz` は GitHub Release に添付しなくなりました。
- npm パッケージは，リリースワークフローが npm にステージし，メンテナが承認した時点で公開されます。
- クレートは crates.io に公開されませんでした。v0.0.5 で公開します。

## v0.0.3

inka 自体には変更がなく，リリースワークフローによるパッケージの公開を直すリリースです。

### 配布

- v0.0.2 では公開に失敗した npm パッケージ `@inka-project/inka-evidence` を npm に公開します。
- Open VSX への公開は，`OVSX_PAT` シークレットが設定されていないとき，トークンの入力を待たずにすぐエラーで失敗するようになりました。

## v0.0.2

`inka init` を追加し，初めて各パッケージをレジストリに公開するリリースです。

### コマンドライン(`inka`)

- `inka init [PATH]` は新しいプロジェクトの雛形として，`inka.toml`，空の `values.toml`，最初の論証を書き出します。
- 書き出したプロジェクトは，そのまま `inka check` と `inka fmt --check` を通ります。
- プロジェクト名の既定はディレクトリ名で，`--name` で変えられます。
- `--phases` は `phases.order` を設定し，その最初の項目が `phases.current` になります(既定は `M0`)。
- `inka init` はファイルを追加するだけで，既存のプロジェクトを上書きすることはありません。

### 配布

- GitHub Release に，x86_64 と aarch64 の Linux(musl)，x86_64 と aarch64 の macOS，x86_64 の Windows 向けのビルド済みバイナリを添付するようになりました。
- プラットフォームごとの VS Code 拡張，Python の wheel と sdist，npm パッケージ，`inka serve --assets` 用の web ビューアのバンドルも添付します。
- すべての成果物にビルド来歴の attestation が付き，`SHA256SUMS` に載ります。
- クレートを crates.io に，`inka-evidence` を PyPI に，`@inka-project/inka-evidence` を npm に公開します。
- VS Code 拡張を `inka-project.inka-vscode` として VS Code Marketplace と Open VSX に公開します。
- VS Code 拡張は `inka-lsp` を同梱し，`PATH` 上のものより先にそれを使います。

### 互換性を壊す変更

- npm パッケージの名前を `@ut-issl/inka-evidence` から `@inka-project/inka-evidence` に変えました。

## v0.0.1

inka の最初のリリースです。inka は，設計の論証を構造化された査読可能な主張として書くためのテキスト DSL です。
リポジトリ内のすべてのパッケージを，このバージョンでまとめてリリースします。

### コマンドライン(`inka`)

- `inka check` はプロジェクトを読み込み，論証の構造上の問題をすべて報告します。
- `inka eval` は論証を評価し，現在成り立っているか，成り立っていないならその理由を示します。
- `inka review` は承認対象を一覧し，対話的に順に確認するか，1 件の判断を記録します。
- `inka fmt` はすべての論証ファイルを正規の書式に書き直します。`--check` では書き直すファイルを一覧するだけです。
- `inka export` は論証を cytoscape の `elements` JSON として出力し，`inka serve` は読み取り専用のグラフビューアを配信します。

### エディタ対応

- `inka-lsp` は診断，ホバー，定義へ移動，参照の検索，リネーム，セマンティックトークンを提供します。
- インレイヒント，承認状態のコードレンズ，ドキュメントのフォーマットも提供します。
- `editors/vscode` の VS Code 拡張は言語を登録し，サーバーを起動します。

### テストエビデンス

- テストエビデンス v1 は，論証から引用できるテスト実行結果の JSON スキーマです。
- `inka-evidence-rust` は cargo-nextest の実行結果からこれを出力します。
- Python パッケージ `inka-evidence` はこれを出力し，pytest プラグインを含みます。
- npm パッケージ `@ut-issl/inka-evidence` はこれを出力し，Vitest アダプタを含みます。

各パッケージは crates.io・PyPI・npm・VS Code Marketplace にはまだ公開していません。
このリポジトリからビルドしてください。
