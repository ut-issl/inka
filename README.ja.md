# inka

説明付きの受け入れを記録しながら論証を構造化するツール
テキストベースかつLSP対応で、反復的な開発に適した設計

## インストール

各 [GitHub Release](https://github.com/ut-issl/inka/releases) は，すべてのパッケージを同じバージョンで，x86_64 と aarch64 の
Linux，x86_64 と aarch64 の macOS，x86_64 の Windows 向けに配布します。

- **コマンドライン。** リリースから `inka-v<version>-<target>.tar.gz`(Windows は `.zip`)をダウンロードし，`inka`，
  `inka-lsp`，`inka-evidence-rust`，`inka-evidence-merge` を `PATH` に置きます。Rust ツールチェインがあれば，
  `cargo binstall inka-cli` が同じアーカイブを取得し，`cargo install --locked inka-cli`(または `inka-lsp`，
  `inka-evidence-rust`)が [crates.io](https://crates.io/crates/inka-cli) からビルドします。
- **VS Code。** [Marketplace](https://marketplace.visualstudio.com/items?itemName=inka-project.inka-vscode) または
  [Open VSX](https://open-vsx.org/extension/inka-project/inka-vscode) から `inka-project.inka-vscode` をインストールします。
  `inka-lsp` を同梱しています。リリースには *Install from VSIX…* 用の `.vsix` も添付されています。
- **Web UI。** `inka` に内蔵されているので，`inka serve` に他のファイルは不要です。自分でビルドしたバンドルを
  使うときは `--assets <DIR>` で指定します。
- **テストエビデンスのアダプタ。** `pip install inka-evidence`(pytest，[PyPI](https://pypi.org/project/inka-evidence/))と
  `npm install --save-dev @inka-project/inka-evidence`(Vitest，[npm](https://www.npmjs.com/package/@inka-project/inka-evidence))。
  Rust のアダプタ `inka-evidence-rust` はコマンドラインのアーカイブに入っています。

リリースの `SHA256SUMS` にすべての成果物が載り，各成果物には GitHub のビルド来歴の attestation が付きます
(`gh attestation verify <file> --repo ut-issl/inka`)。リリースの作り方は [RELEASING.ja.md](RELEASING.ja.md) を参照して
ください。

## QuickStart

inka のプロジェクトは，`inka.toml` と `argument/` 以下の `*.inka` を持つディレクトリです。
このリポジトリには 3 つ入っているので，以下はリポジトリのルートでそのまま実行できます。
`tests/fixtures/aocs`(衛星の姿勢制御の論証)，`tests/fixtures/dogfood`(inka 自身についての論証)，
`tests/fixtures/review-loop`(手順 6 のレビューを一度通した論証)です。

コマンドには Rust ツールチェイン，手順 3 の Web UI には Node.js が必要です。

### 1. 論証を検査する

`check` はプロジェクトを読み込み，構造上の問題をすべて報告します。未定義の参照，id の重複，依存の
循環，objective の不在，どの objective からも到達できないノード，まだどの hold にも登録されていない
defeater などです。問題がなければ何も出力せず，終了コード 0 で終わります。

```console
cargo run -p inka-cli -- check tests/fixtures/aocs
```

指摘は該当箇所のスニペットとして表示されます。エラーがあれば終了コード 1，警告のみなら 0 のままです。

毎回 `cargo run -p inka-cli --` と打つ代わりに，`inka` コマンドを PATH に入れるには:

```console
cargo install --locked --path crate/inka-cli
```

以降はこのバイナリを使います。

### 2. 論証を書き出す

`export` は論証を cytoscape.js の `elements` JSON として標準出力に書き出します。これが inka の
機械可読なインタフェースです。JSON を読めるものなら何でも利用できるので，論証を読む手段が内蔵の
Web UI だけに閉じることはありません。

```console
inka export tests/fixtures/aocs > aocs.elements.json
```

各ノードは id・discharge モード・namespace・展開済みの description・タグ・objective の根かどうか・
証拠ターゲット・期限・付随するコメントを持ちます。各辺は `supporters:` か `defeaters:` のリストの項目 1 つで，
そのリストを持つブロックから項目が指すブロックへ向かい，その項目に付いたコメントを持ちます。defeater への辺は
`"kind": "defeater"` を持ちます。論証の用語・図・表は `item` を持つ要素として，それらへの参照は
`"kind": "reference"` の辺として，そのあとに続きます。`inka items` は，それらを，参照するノードとともに
一覧します。出力は決定的なので，実行ごとの差分がきれいに取れます。
読み込めない論証や，グラフにエラーがある論証は何も書き出しません。登録されていない defeater のように
`check` だけが見るものでは止まりません。

### 3. Web UI をビルドする

Web UI は [`web/`](web/README.md) 以下の静的なフロントエンドバンドルで，Wasm でビルドした core(`npm run core`。Rust と
wasm-pack が要ります)とともに，`inka` がコンパイル時に埋め込みます。最初に一度ビルドし，その後 `inka` をビルドし
直して取り込ませます。

```console
cd web
npm install
npm run core
npm run build
cd ..
cargo build -p inka-cli
```

`crate/inka-cli/web-dist` が生成され，クレートのビルドスクリプトがこれをバイナリに取り込みます(Web UI 入りの `inka`
を得るには，`cargo install --locked --path crate/inka-cli` はこの手順の前ではなく後に実行してください)。リリースの
バイナリには最初から入っています。

### 4. ブラウザでレビューし，探索する

`serve` は Web UI を配信し，そこに論証を渡します。このように起動した場合は read-only で，配信される
どこからも論証・レコード・その他の状態は変更できません(`inka auth` で得た有効な証明書がある端末では，代わりに
証明書のレビューする人として署名して記録し，起動時にそう示します。`inka auth` は端末に表示したコードで GitHub に
ログインし，証明書を端末に保存します。ログインから 90 日経たないあいだは，inka が尋ねずに証明書を更新します)。
ページを読み込むたびにプロジェクトを読み直すので，編集や
新しいレコードはサーバを再起動しなくても再読み込みで反映されます。`check` に通らないプロジェクトは，直るまで
その診断として表示されます。

```console
inka serve tests/fixtures/aocs
```

<http://127.0.0.1:8080> を開きます。面は 2 つあり，どちらにもサイドバーがあって，レビューキューと
全ノードを一覧し，id と description で検索できます。

- **Review** は `inka review --list` が出力するキューを，対象 1 つずつ辿ります。各対象は局所ビュー
  (description，証拠への参照，supporter と defeater の description，期限と，それぞれに付いたコメント)として
  表示され，description は Markdown として描画されます。対象に適用されている hold も表示されます。
- **Graph** は論証全体を，各ノードのモード・id・ステータス・description を載せたカードとして表示
  します。objective とそれが並べるノードが見える状態で開き，カードを展開して深く進み，カードをクリックすると
  その局所ビューがグラフの横に開きます。`Esc` で閉じます。

すべてのノードは `inka eval` の評価結果を示し，`established n/m` の件数は常に表示されます。

ブラウザでレビューするには，レビューする人を指定して起動します。

```console
inka serve tests/fixtures/dogfood --as iwata
```

このときレビュー面は，`inka review` と同じ順で各対象を扱います。まずノードへの判断(賛成の立場では Accept，
Place hold，Abstain，Raise defeater，反対の立場では Mark resolved，Not resolved，Answer defeater)を受け，
次にノードに適用されている hold を 1 つずつ，Release hold，Abstain，Turn into defeater で扱います。判断は
`inka review --as iwata` が書くのと同じレコードを `records/iwata.jsonl` に追記し，そこで書いた defeater は
hold 付きで論証に書き込まれます。また，ポリシーのページでレビューする人が頼んだときには，記録するサーバは
`inka policy accounts` と同じように，ポリシーファイルのロールの中の名前をアカウントに書き換えます。
サーバが変更できるのはこれだけです。誰として記録するかはサーバ起動時に
固定されます。記録するサーバのページは，開いたときにまだどの hold にも登録されていない defeater を登録し，サーバは
ループバックアドレスでのみ待ち受け，自分のページからの判断だけを受け付けます。また，対象が画面に出ていた内容のままで
ある場合にだけ記録します。

主なオプション: `--port`(既定 8080)，`--host`(既定はループバック。査読中の論証をネットワークに
公開しない)，`--assets <DIR>`(内蔵のバンドルの代わりにディスク上のものを配信する。
ページが記録できるのは，バンドルの core がサーバと同じバージョンのときだけ)。手順 2 の
cytoscape JSON は `inka export` でのみ得られ，サーバは配信しません。

### 5. 自分のプロジェクトを始める

`init` は新しいプロジェクトの雛形を作ります。`inka.toml`，空の `values.toml`，そして
`argument/objective.inka` の最初の論証(fiat を 1 つ supporter に持つ objective)で，そのままで `check` と
`fmt --check` を通ります。

```console
inka init my-argument
```

ディレクトリがなければ作成します。プロジェクト名は既定でディレクトリ名です(`--name` で上書き)。
`init` はファイルを追加するだけで，作成するファイルのどれかが既にあれば何も書かずに失敗します。

こうして作ったプロジェクトには，フェーズもポリシーもありません。どの対象も，誰か 1 人の受け入れを必要とします。
`--phases BBM,EM,FM` を付けると，`init` はポリシーのファイル `project.inkapolicy` も書きます。このファイルは
フェーズを宣言し，先頭を現在のフェーズにします。`init` はこのファイルを `inka.toml` の `[policy]` に書きます。
ポリシーは論証と同じようにレビューします。ポリシーが正式でないあいだ論証は成立しないので，
プロジェクトのディレクトリで `inka review --policy --as <reviewer>` を実行して，ポリシーの部分を受け入れてください。ノードが誰の受け入れを必要とするかも，
ポリシーに書きます。[ポリシー言語](docs/ja/design/policy-language.md)を参照してください。

論証では，description が使う用語・図・表(項目)を 1 度だけ定義し，`{@id}` で参照できます。`{@id}` は
その項目の表示名として読まれます。aocs の例は `argument/items.inka` と `argument/pointing.inka` でこれを
使っています(description は途中まで)。

````text
term rw #actuator {
    ```
    A reaction wheel: a flywheel whose speed is changed to exchange angular
    momentum with the body.
    ```
    name: "reaction wheel"
}

bind actuator_authority_ok {
    ```
    Each {@rw} in {@wheel_layout} carries a torque and momentum margin of at least {$wheel_momentum_margin} …
    ```
    veriq: "aocs.verify_momentum_budget"
}
````

`figure` は，このほかに `file:` でプロジェクト内の画像ファイルを指し，`table` は本文に行を持ちます。
項目はノードではなく，項目そのものを受け入れることはありません。項目は，それを参照する各ノードへの受け入れが
対象とする内容の一部です。そのため，表示名，本文，項目へのコメント，画像のどれかを変えると，値を変えたときと
同じく，それらの受け入れは古くなります。`inka items` は，項目を，それぞれを参照するノードとともに一覧します。

```console
inka items --path tests/fixtures/aocs
```

`init` は `.gitattributes` も書きます。中身は `records/*.jsonl -text`，`records/views/** -text`，
`records/policies/** -text` の 3 行です。レコードは git の履歴とバイト単位で比べるので，checkout のときに git が改行を変換しては
いけません。`core.autocrlf` を設定したマシンでは，git はこの変換をします。すでに `.gitattributes` が
ある場合は手を加えず，追加すべき行を表示します。inka が書く git のルールはこれだけです。`.inka.lock` を
無視する設定は書きません。

これらの行なしで作られ，CRLF で checkout されたプロジェクトでは，`inka eval` が止まり，該当する
ファイルを表示します。ファイルから欠けているものはありません。改行を LF に戻す必要があります。

```console
inka fmt my-argument
```

`fmt` は，レコードのファイルで LF の直前にある CR を取り除き，ほかは何も変えません。CRLF のまま
コミットされたファイルには手を加えません。git を実行するのは HEAD を読むためだけで，ステージも
コミットもしません。まだコミットしていないレコードは，ファイルに残ります。そのあと，git が再び変換
しないように，プロジェクトのディレクトリの `.gitattributes` に `inka eval` が示す行を書きます。

- CRLF のファイルがあるうちは，レコードをステージもコミットもしないでください。変換が無効だと，git は
  CRLF の行をそのまま保存し，コミット済みのすべての行が書き換わります。checkout し直すために
  `records/` を削除することもしないでください。git が追跡していない，あるいは無視しているレコードの
  ファイルが失われます。
- `inka eval` が欠けた行や変更されたビューも報告しているときは，先にそれを元に戻してください。

もう一度 `inka eval` を実行し，ファイルが表示されなくなったら，いつものようにコミットします。

### 6. 評価してレビューする

`check` が問うのは論証が正しい形をしているかで，`eval` が問うのはそれが今成り立っているかです。
成立しているノードの数と，成立していない各ノードについてその理由を報告します。すべてのノードが成立
しているときだけ終了コード 0 で終わり，`--json` を付けると同じ結果を他のツール向けに書き出します。

```console
inka eval my-argument
```

作ったばかりのプロジェクトは，まだ誰も受け入れていないので何も成立していません。

```text
established 0/2
blame:
  objective:goal: no acceptance covers the current content
  fiat:premise: no acceptance covers the current content
```

`review` は判断を待っている対象を示し，`--as` で指定したレビューする人として，それに対する判断を記録します。

```console
inka review --path my-argument --as alice --list
inka review --path my-argument --as alice premise --accept
inka review --path my-argument --as alice goal --accept
```

`--list` も対象も指定しなければ，`review` は待ち行列を対話的に順に巡ります。待ち行列は部分木ごとに
葉から根へ向かって並ぶので，あるブロックはその下にあるすべてのブロックの後に出てきます。判断を受けられない
ブロック(期限が過ぎたもの，どの objective からも届かないもの)は，その理由とともに一覧に示され，提示は
されません。対象は，自分が並べている各ノードを `inka eval` が与える状態とともに示し，そのノードが blame
されている場合はその理由も示します。

判断はすべて `records/<reviewer>.jsonl` に追記され，判断を与えた局所ビューは `records/views/` に保存されます。
書き換えられることはありません。賛成の立場での accept と反対の立場での resolved が*受け入れ*で，受け入れは
そのとき示された内容に対するものです。ブロックを編集するとその受け入れは changed since accepted になり，
局所ビューにその文面を含むブロックの受け入れも同じになります。そうなったブロックは待ち行列に戻ります。

判断を記録すると，プロジェクトのディレクトリに空のファイル `.inka.lock` が残ります。inka は書き込みの間
このファイルをロックし，削除はしません。データは入っていないので，git に表示させたくない場合は
プロジェクトの `.gitignore` に `.inka.lock` を追加してください。

待ち行列は `--as` で指定したレビューする人ごとのものです。どのブロックも全員がレビューできるので，
ほかの人が受け入れたブロックも，自分が現在の内容を受け入れるまでは「accepted by others」として
提示されます。

異議のあるレビューする人は hold を置きます。hold には理由が必要です。hold は release がそれを指定するまで
有効なままで，受け入れても編集しても解除されません。

```console
inka review --path my-argument --as bob premise --hold --comment "cite the source of this claim"
inka eval my-argument
```

```text
established 0/2
blame:
  fiat:premise: on hold by bob, placed on fiat:premise: cite the source of this claim
holds:
  sha256:abde1d21… by bob on fiat:premise: cite the source of this claim (in force on premise)
```

release は，`inka eval` と `inka review --list` が表示する識別子か，その数字の先頭 8 桁以上で hold を指定し，
これも理由が必要です。解除したあとは，`inka eval` は `established 2/2` を報告します。

```console
inka review --path my-argument --as bob --release abde1d21 --comment "the source is cited now"
```

それ自体が主張である異議は，defeater として書きます。defeater は，反論する相手のノードの `defeaters:` に
並べたブロックです。defeater は反対の立場にあり，defeater が立っているあいだは，そのノードは成立しません。

````text
fiat premise {
    ```
    A claim taken as given until structure or evidence supports it
    ```
    defeaters: doubt
}

fiat doubt {
    ```
    The claim was only checked at room temperature
    ```
}
````

すると `inka check` は ``defeater `doubt` is not registered`` で失敗します。最初のセッション(判断を付けない
`inka review --as alice`，または `inka serve --as alice`)が専用の hold でこれを登録し，
`registered fiat:doubt from source: recorded a hold on it in records/alice.jsonl` と表示します。defeater には，
その defeater の `defeaters:` に並べたノードで答えます。対話的な walk では `answer [d]efeater` がそれを書きます。
ここでは `doubt` が `thermal_test`(熱真空試験が温度範囲全体をカバーするというブロック)を並べ，次の
セッションがそれも登録します。defeater は，resolved が記録され，どの hold も適用されておらず，その答えが
成立しているときに退けられます。

```console
inka review --path my-argument --as alice --release <hold on thermal_test> --comment "the report is attached"
inka review --path my-argument --as alice thermal_test --accept --comment "test report TV-12 read"
inka review --path my-argument --as alice --release <hold on doubt> --comment "answered by thermal_test"
inka review --path my-argument --as alice doubt --resolved --comment "the thermal test answers it"
inka review --path my-argument --as alice premise --accept
inka eval my-argument
```

`premise` は `doubt` を並べたことで局所ビューが変わったので，もう一度 accept します。`thermal_test` の
accept に理由が付いているのは，alice がそれを登録した hold という記録をすでに持っているからです。このあと
`inka eval` は `established 4/4` を報告します。`tests/fixtures/review-loop` はこのループを 3 人のレビューする
人で一度通したもので，その README に `inka eval` の出力があります。

ほかの判断: `--abstain` は判断しないことを，ノードに対して，または `--on <hold>` で hold に対して記録します。
`--reattach <hold> --to <node>` は，ノードがなくなった hold を別のノードに置き直します。`--dismiss` は，証拠を
集められない反対の立場の bind を退けます。`--until <phase>` は，`--accept`，`--resolved`，`--dismiss` に，
ポリシーのフェーズまでという留保を付けます。プロジェクトがそのフェーズを過ぎると，そのレコードは数えられなくなり，
`inka eval` は除外したレコードとしてそれを示します。`--all` は判断済みのものも含めてすべての対象を巡ります。
`--tag`，`--state`，`--namespace` は，一覧と walk を，タグの付いた対象，あるレビューの状態の対象，ある名前空間の
対象に絞り，`--order` はそれらを `leaves-up`，`roots-down`，ファイル順（`file`），id 順（`id`）に並べます。

`eval` はレコードを git の履歴とも照合します。コミットにあった
レコードの行がなくなっていると，評価は止まります。この検査が見るのは最後のコミットだけです。
`--since <commit>` を付けると，指定したコミットより後のすべてのコミットを検査します。共有ブランチは，
履歴をすべて取得した clone の上で，プルリクエストのコミットに対して CI でこれを実行して保護します。

```yaml
- uses: actions/checkout@v7
  with:
    fetch-depth: 0
- run: inka eval my-argument --since ${{ github.event.pull_request.base.sha }}
```

この検査が比べるのは，いまあるコミットです。rebase や force push で書き換えられたブランチには，
それまであったコミットがもうないので，それらとは何も比べません。共有ブランチを書き換えさせない
ことは，ホスティングサービスのブランチ保護で行ってください。

### 7. 整形して編集する

`fmt` はすべての論証ファイルを正準のレイアウトに書き換えます。`fmt --check` は変更されるファイルを
列挙し，1 つでもあれば失敗するので CI に向いています。5 で述べたとおり，git の変換で CRLF になった
レコードのファイルの改行も LF に戻します。

```console
inka fmt my-argument
```

編集には [VS Code 拡張](editors/vscode/README.md) が `inka-lsp` を動かします。入力に追従する診断，
補完，ホバー，定義へ移動，参照の検索，リネーム，インレイヒント，各ブロックの状態を示すコードレンズ，そして `inka fmt`
と全く同じ出力の整形を提供します。

### 次に読むもの

- [`docs/`](docs/ja/index.md) — 概念，仕様，各出力の設計
- [`web/README.md`](web/README.md) — Web UI と `inka serve` の契約，および開発方法
- `inka <command> --help` — 各コマンドの全オプション

## pre-commit のセットアップ

このリポジトリでは，[pre-commit](https://pre-commit.com) と互換性のある [prek](https://prek.j178.dev) を推奨しています。

```console
prek install --hook-type pre-commit --hook-type pre-push
```

`pre-commit` を使う場合は，上のコマンドの `prek` を `pre-commit` に置き換えてください。

## ライセンス

次のいずれかのライセンスで提供します。どちらを適用するかは利用者が選べます。

- Apache License, Version 2.0([LICENSE-APACHE](LICENSE-APACHE) または <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license([LICENSE-MIT](LICENSE-MIT) または <https://opensource.org/licenses/MIT>)

貢献者が明示的に別段の意思表示をしない限り，Apache-2.0 ライセンスの定義に従い，貢献者が本作品に取り込まれることを意図して提出したあらゆる貢献は，追加の条件なしに上記のデュアルライセンスで提供されるものとします。
