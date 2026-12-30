# inka — コマンドライン

レビューについてコマンドラインが定めること。`inka review` が受け取る引数、出力する内容、拒否する内容である。
何を記録できるかの規則は `spec.md`(記録)のもの、言葉は `web-ui.md`(言葉)のものであり、この文書は
ターミナルがそれらをどう書くかを述べる。この文書はコマンドラインの実装に合わせて書き足し、実装したこと
だけを書く。
英語版(正): [English](https://www.space.t.u-tokyo.ac.jp/inka/design/cli/)

## 基盤

- ターミナルは、ほかと同じフロントエンドの 1 つである(`spec.md` の「フロントエンド」)。ページの読み取りと
  判断の記録は、core がレビューのために公開する 2 つの関数だけを通じて行う。何を記録できるかの規則も、
  ノードやキューの状態も、コマンドラインでは決めない。
- 書き込みはすべてプロジェクトのストレージを通し、その判断のために読んだ内容が変わっていないときにだけ
  行う。プロジェクトが変わっていた判断は、何も書かない。
- 論証ファイル・ポリシー・取り込んだ証拠・レコードから来たテキストは、端末を操作しうる文字を含んだまま
  端末に届くことがなく、文字を捨てられることもない。`inka review` は、タブを除く制御文字と、双方向の
  埋め込み・上書き・分離の制御文字を、それぞれ代わりの表示で描く。代わりの表示はコードポイントで、
  `<U+202E>` の形である(文字の一覧は `spec.md` の「フロントエンド」)。こうしたテキストを出力するところ
  すべてでそうする。一覧・対話モード・1 つの判断のあと、description・コメント・id・証拠ターゲット・テストの
  契約本文、hold・defeater・受け入れてからの差分が示すテキスト、ポリシーのレビューである。そのため、
  コメントの中のエスケープシーケンスは実行されずに読める(`// red <U+001B>[31malert`)。こうした文字だけが
  違う 2 つのテキストは、違う出力になる。
  - 出力に装飾があるとき、代わりの表示は反転表示にする。反転だけを入れて切るので、前後のテキストの色は
    そのあとも続く。枠の幅は、代わりの表示を含めたテキストの幅に合わせる。
  - 装飾がないとき(パイプ、`NO_COLOR`、`--color never`)、代わりの表示は `<U+202E>` だけになる。色のない
    状態が語だけになるのと同じで、何も足さず、テキストの側もエスケープしない。このとき、論証に同じ文字を
    打ったものと同じに読める。2 つを区別するのは `inka check` である。こうした文字はすべて、ファイル・行・桁を
    添えて警告し、打った文字については何も警告しない。
  - テキストを 1 行に出すところ(コメント付きの hold、理由)では、その中の改行(LF)を `<U+000A>` と描く。
    そうしないと、レイアウトにない位置で行が折れる。複数行で示すテキスト(description、プロパティの上の
    コメント、契約本文)は、LF で行を分ける。
  - 標準エラーに出すメッセージには装飾がなく、代わりの表示はそのままの文字で出る。
  - `inka review` の外でも、コマンドがプロジェクトについて人が読むために出力するものは同じである。指摘
    (エラーと警告。抜粋の有無を問わない)はすべて 1 か所で出力し、そこでメッセージ・ファイルの名前・抜粋の
    中のこうした文字を代わりの表示にする。抜粋の見出しは、書かれたままのファイルでの行と桁を示す。
    `inka eval` が人のために出力するレポートには装飾がなく、全体を同じように描く。そのため、エスケープ
    シーケンスを含むファイル名や id は、`inka check`・`inka eval`・`inka review` が人のために出力するものの
    中では読めるだけで、実行されない。
  - プログラムのための出力は別である。JSON 出力(`inka eval --json` や、ほかのコマンドが出すもの)は
    データであり、テキストをそのまま、代わりの表示なしで持つ。コメントに U+202E がある hold は、そこに
    その文字を持つ。JSON がエスケープするのは JSON が求めるもの、つまり U+0020 より下の制御文字だけである。
    描くのは、その出力を読む側である。
- 拒否した判断は何も書かず、標準エラーに `error:` と理由を出力し、終了コード 1 で終了する。引数だけで
  意味が決まらないもの(判断のフラグがないノード、同時に 2 つの判断など)は使い方の誤りであり、
  プロジェクトを読む前に終了コード 2 で終了する。
- 記録する `inka serve`(`--as` を付けて起動したもの、または有効な証明書のある端末でループバックアドレスに
  起動したもの。後述「署名」節)は、自分と同じバージョンの core で計算するページのためにだけ、書き込みと
  署名を行う。サーバはページの中の core が決めたことを書き、判断をやり直さない(`web-ui.md` の「基盤」)。
  そのため、その core はこの inka のものでなければならない。コマンドラインが `[project] inka-version` に
  ついて行うことと同じである。別のバージョンの inka は、計算せずに止まる(`spec.md` の「バージョン」)。
  - サーバに書き込みや署名をさせるリクエスト(`POST /api/write`、`POST /api/sign`、`POST /api/accounts`)は
    どれも、ページの core のビルド元である inka のバージョンを示す。サーバはそれを自分のバージョンと、
    プレリリースのタグも含めた文字列の全体で比べる。どの規則がどのバージョンで入ったかの一覧は持たない。
    古い core も新しい core も同じように拒否する。
  - 別のバージョンを示すリクエストと、バージョンを示さないリクエストは拒否し、何も書かない。
    `` this page computes with the core of inka 0.0.12, and this server is inka 0.0.13: a recording server
    writes only what a page computing with the core of its own version decided; nothing was written. Load the
    page again from this server, or record with inka 0.0.12 `` と応答する。ページはこの文を表示し、
    再試行しない。
  - `inka` に組み込んだバンドルはその inka の core を持つので、サーバが自分だけで配信するページは常に
    記録できる。`inka serve --assets <DIR>` は、その代わりにディスク上のバンドルを配信する。その core は、
    バンドルをビルドしたときのものである。その core が別のバージョンなら、`--as` の指定にかかわらず、
    ページは read-only になる。論証を表示し、判断の操作を出さず、セッションを開始せず、
    `Nothing is recorded from this page: …` と、両方のバージョンを添えて表示する(`web-ui.md` の
    「判断の記録」)。そのようなバンドルで記録するには、配信する inka と同じソースからバンドルをビルドする。
  - 読み取りにはバージョンの確認がない。どの core のページも、プロジェクトを受け取って表示する。
- レコードの判断を示すところでは(`inka eval`、`inka review --list`、対話モードのどこでも)、判断した人と、
  判断を作成したフロントエンドを、すべてのフロントエンドに共通の言葉で示す(`spec.md` の「本人確認」)。
  署名のあるレコードは `✓ <表示名> <<レビューする人>>`、署名のないレコードは `? <レビューする人>` と書き、
  そのあとに `in the browser`、`in inka serve`、`in inka review`、`on the command line` のどれかを続ける。
  たとえば `on hold by ✓ Iwata Taro <iwata> in inka serve, placed on fiat:leaf: …` や
  `fiat:leaf  ? sato on the command line accepted an earlier version` である。複数の人はカンマで区切り、
  同じ人でもレコードを作成したフロントエンドごとに 1 回ずつ示す。並びはレビューする人の名前の順で、
  署名のあるものを署名のないものより先にする。同じ名前で同じフロントエンドのレコードでも、署名のあるものと
  ないものは 2 件として示す。署名のないレコードの名前は本人確認されていないからである。表示名が同じ 2 人は、
  併記したレビューする人の名前で区別できる。
  `inka eval --json` では、それぞれをオブジェクトで表す。`reviewer` はレコードの `approver`、`display_name` は
  検証した証明書の表示名(署名のないレコードでは `null`)、`frontend` はレコードと同じ綴りである。

## コマンドラインで 1 つの判断を記録する

`inka review --as <reviewer>` に判断のフラグを付けると、その判断を 1 つ記録して終了する。このときページは
表示しない。レコードはそのことを示す。`frontend` は `review-args` であり、これは、人がページを見ずに
レコードを作れる唯一のフロントエンドの値である(`spec.md` の「本人確認」)。

### フラグ

| 判断 | 引数 |
| --- | --- |
| Accept | `<node> --accept [--comment <text>] [--until <phase>]` |
| Mark resolved | `<node> --resolved [--comment <text>] [--until <phase>]` |
| Place hold | `<node> --hold --comment <text>` |
| ノードへの Abstain | `<node> --abstain [--comment <text>]` |
| hold への Abstain | `--abstain --on <hold> [--comment <text>]` |
| Dismiss | `<node> --dismiss --comment <text> [--until <phase>]` |
| Release hold | `--release <hold> --comment <text>` |
| Reattach hold | `--reattach <hold> --to <node> [--comment <text>]` |

- `--hold` は hold を置くことだけを意味する。すでにある hold は、それに対して行う操作のフラグで指定する。
  `--release <hold>`、`--abstain --on <hold>`、`--reattach <hold>` である。hold についての判断は、ノードを
  指定しない。
- 文面がほかの場所にもあるノード(kind とビューハッシュが同じノードが、別のノードの下にある)への
  hold は、場所ごとの hold として記録する(`spec.md` の「記録」)。レコードごとに 1 行を出力し、
  複数ある理由をもう 1 行で示す。`recorded 2 holds, one for each place this text stands` である。
  どの hold も、その文面を持つすべてのノードに適用される。そのため、それぞれのノードにすべての hold が
  表示され、hold は 1 つずつ解除する。
- ラベルは、ノードの立場と別には選べない。反対の立場のノードへの `--accept` と、賛成の立場のノードへの
  `--resolved` は拒否する。メッセージは、ノードがどちらの立場にあるかと、その立場のノードが受け取る
  フラグを示す。
- 証拠がない bind(取り込んだテストの証拠のどれもそのテストを持たない、または veriq の証拠がまだ評価されて
  いない bind)は、`--hold` と `--abstain` を受け取り、反対の立場では `--dismiss` も受け取る(`spec.md` の
  「立場」)。その bind の立場に合う受け入れのフラグ(賛成の立場では `--accept`、反対の立場では `--resolved`)は、
  証拠がない理由を示して拒否する。`` `shown` takes no accept now: no imported test evidence provides
  `t::shown` `` である。もう一方のフラグは、ほかのノードと同じく、まず立場について拒否する。ほかのノードへの
  `--dismiss` は、dismiss が何のためのものかと、そのノードがそうした bind でない理由を示して拒否する。
  `` `shown` cannot be dismissed: a dismissal sets aside a bind of the con side whose evidence is not
  imported, and `shown` is on the pro side `` である。理由は `is no bind` や `has its evidence` のことも
  ある。
- `--until <phase>` は `--accept`、`--resolved`、`--dismiss` と組み合わせる。レコードはそのフェーズを
  `until` として持つ。これはレビューする人自身の留保で、プロジェクトがそのフェーズを過ぎると、その
  レコードは数えない(`spec.md` の「評価の意味論」)。このフラグがなければ、レコードは `until` を
  持たない。レコードを確認する行は、フェーズを示す。
  `recorded accept of fiat:leaf until M1 in records/bob.jsonl` である。
  - フェーズは、ポリシーの `phases` にあるもののうち、現在フェーズかそれより後のものである。それ以外は、
    規則が理由を示して拒否し、終了コード 1 で終了する。フェーズのないプロジェクトでは
    `` `until: M1` names a phase, and the project has none: the phases are declared by `phases` and `current`
    in the policy ``、プロジェクトにないフェーズでは
    `` unknown phase `M9` in `until`; the `phases` of the policy lists `M0`, `M1` ``、プロジェクトが過ぎた
    フェーズでは `` the current phase `M1` is past `until: M0`: the record would count for nothing `` である。
  - 判断のフラグがないとき、`--hold`、`--abstain`、`--release`、`--reattach`、`--list`、`--policy` と
    組み合わせたときは、`--until` は使い方の誤りである。hold、abstain、release にはフェーズまでという留保を
    付けない。ポリシーの部分へのレコードにも付けない。
- 規則が求めるコメントは、引数の解析ではなく規則が求める。`--comment` のない `--hold`、`--release`、
  `--dismiss` は、
  ほかの拒否と同じく、規則の文で拒否し、終了コード 1 で終了する。レビューする人がすでに判断した対象への
  さらなるレコードも同じである。判断は変更でき、その理由は残る。

### hold の指定

- hold は、そのレコードの識別子で指定する。`sha256:` と 16 進 64 桁であり、`inka eval` と
  `inka review --list` が出力するものである。
- 識別子の先頭 8 桁以上でも指定できる。`sha256:` は付けても付けなくてもよい。ただし、その桁で始まる
  識別子を持つ記録済みの hold が 1 つだけのときに限る。複数あるときは判断を拒否し、該当する hold を、
  誰がどこに置いたかとともに一覧する。桁を増やせば 1 つを指定できる。1 つもないときも判断を拒否する。
- 先頭の桁による指定は、解除済みのものを含む、記録されたすべての hold から探す。したがって解除済みの
  hold の先頭の桁には、規則が答える。その hold はすでに解除されている、と。

### 出力

- 書いたレコード 1 つにつき 1 行を標準出力に出力する。
  `recorded <label> of <kind>:<id> in <store>/<file>.jsonl` である。ファイルはレコードが入ったファイルで
  あり、レビューする人の名前の大文字と小文字が、指定したものと違うことがある(`spec.md` の「レコード」)。
- hold についてのレコードは、その hold と、括弧の中にその hold が置かれた対象を示す。
  `recorded release of <hold> (on <kind>:<id>) in <store>/<file>.jsonl` である。hold への abstain も、
  `abstain` で同じ形になる。
- 付け直しは、同時に書く 2 つのレコードについて 2 行を出力する。付け直し先の新しい hold、次に古い hold の
  release である。
- 反対の立場にあってまだ退けられていないノードに適用されていた hold を解除したあとは、もう 1 行で、
  そのノードに残っている hold の数と、誰のものかを示す。
  `2 holds remain on fiat:doubt: by ? bob on the command line, ? carol in inka review` である。1 つも残っていなければ、そのことと、ノードを消せることを示す。
  `no hold remains on fiat:doubt: it can be removed` である。そのようなノードを、宛先を失った hold を
  残さずに論証から消せるのは、そのノードの hold がすべて解除されてからである。
- hold を指す release がその hold へのポリシーの `release` 規則を満たさず、解除しても hold が終わらない
  ときは、もう 1 行で、hold が適用されたままであることと、その理由を示す。
  `` hold sha256:… stays in force: the releases do not meet the rule `release *` of the policy `` である。
- セッションが覆った hold(`spec.md` の「記録」)を解除したあとは、それを覆っている hold ごとにもう 1 行で、
  その hold が残ることを示す。独立した hold だからである。
  `hold sha256:… by ? carol in inka review remains on fiat:twin: it was placed to cover the released hold on
  structure:right, and is released on its own` である。

### hold の付け直し

- `--reattach <hold> --to <node>` は、全体の結果を不合格にしている hold を、指定したノードに置く。そこへの
  新しい hold と古い hold の release を、1 回の書き込みで両方書くか、どちらも書かない。
- 付け直せるのは、全体の結果を不合格にしている hold だけである。どのノードにも適用されていない hold と、
  経路の 1 つを失った hold がそうである。後者は、ほかのノードに適用されたままでも付け直せる。全体の結果を
  不合格にしていない hold は、付け直すのではなく解除するものであり、拒否のメッセージはそのことを示す。
  hold が置かれた立場と違う立場の付け直し先は拒否する。
- ポリシーのもとでは、hold への `release` 規則がその release を決して数えない付け直しを、規則と理由を示して
  拒否する。新しい hold も release も書かない(`policy-language.md` の「hold」節の「誰が付け直せるか」)。
  コマンドは失敗する。セッションはそのことを示してキューへ進み、終わるときに失敗する。

### 署名

- 端末の鍵とその証明書(`spec.md` の「本人確認」)は、inka の設定ディレクトリにある 2 つのファイルである。
  `device_ed25519` はパスフレーズのない OpenSSH の秘密鍵、`device_ed25519-cert.pub` はその OpenSSH の
  証明書である。ディレクトリは、Linux では `~/.config/inka/`(`XDG_CONFIG_HOME` が絶対パスなら
  `$XDG_CONFIG_HOME/inka/` で、相対パスは無視する)、macOS では `~/Library/Application Support/inka/`、Windows では
  `%APPDATA%\inka\` で、環境変数 `INKA_CONFIG_DIR` で別のディレクトリを指定できる。ファイルを置くのは
  `inka auth` で ([ログイン](#ログイン-inka-auth))、`inka review` と `inka serve` は読み、書くのは更新した証明書
  だけである ([更新](#更新))。
- 証明書が有効なのは、隣にある鍵を証明し、inka が同梱する発行者の鍵で検証でき、証明書の形
  (`spec.md` の「本人確認」)を満たし、端末の時計の時刻で有効期間内にあるときである。Unix では、ssh が
  秘密鍵に求めるのと同じく、鍵のファイルを所有者だけが読み書きできることも要る。有効な証明書があるとき、
  `inka review` と記録する `inka serve` が書くレコードはすべて、証明書のレビューする人として署名される。
  判断、hold、release、セッションが登録や被覆のために置く hold も含む。
  - `--as` がなければ、`inka review` は証明書のレビューする人として記録する。
  - `--as` がなければ、ループバックアドレスの `inka serve` も証明書のレビューする人として記録し、起動時に
    そう示す: ``inka serve: recording decisions as `iwata` in records/iwata.jsonl, signed with the
    certificate on this device``。記録するサーバーはループバックアドレスでだけ待ち受けるので、それ以外の
    アドレスでは read-only のままである。端末に証明書のファイルがあれば(有効かどうかは問わない)、そのことを
    示す: `inka serve: read-only: a server that listens beyond this machine does not record, even with the
    certificate on this device`。
  - `--as` に証明書の名前を指定したとき(大文字小文字は問わない)は、証明書の綴りで記録する。
  - `--as` に別の名前を指定したときは、何も読む前に拒否し、何も書かない:
    `` error: the certificate on this device is for `iwata`; `--as sato` cannot record under another name ``。
    `inka review --list` は何も記録しないので拒否しない。`--as` の名前のレビューする人のキューを、端末に
    証明書がないときにその人が見るとおりに表示する。
- 使えない証明書(期限切れ、まだ有効でない、発行者の鍵で検証できない、別の鍵の証明書、鍵にパスフレーズが
  ある、鍵を所有者以外が読み書きできる、ファイルが読めない)は、理由とともに警告し、レコードは `--as` の
  名前で署名なしで書く:
  `` warning: the certificate on this device cannot sign: the certificate expired at 2026-12-08T00:00:00Z;
  records are written unsigned, under --as; `inka auth` gets a new certificate ``。所有者以外が触れられる
  鍵は、すべきことと一緒に示す: `` …: ~/.config/inka/device_ed25519 can be read or changed by others than
  its owner; `chmod 600` it; … ``。このとき `--as` がなければレビューする人がいない。`inka review` は
  `--as` がないときの使い方のエラーで止まり、終了コードは 2 である。`inka serve` は read-only になり、警告は
  署名なしのレコードの代わりにそのことを示す: `the server is read-only`。
- 端末に証明書がなければ、レコードは `--as` の名前で署名なしで書き、そのことは何も言わない。`--as` の
  ない `inka serve` は read-only である。
- セッションは、レコードごとに時刻を時計から取る。時刻が証明書の有効期間の終わりを過ぎたレコード
  (証明書より長く続いたセッション)は拒否して書かず、理由と、`inka auth` で新しい証明書を得られることを示す。

## ログイン: `inka auth`

`inka auth` は、端末が署名するのに要るもの、つまり鍵と、GitHub (`--provider google` なら Google) でログインした
後に発行者 (`issuer.md`) から受け取るその鍵の証明書を用意する。フラグは `--provider <github|google>` (省けば
`github`) と `--display-name <NAME>` である。`--stop` を付けると、代わりに鍵を止める (後の「鍵を止める」)。

- **鍵。** 設定ディレクトリに `device_ed25519` がなければ、`inka auth` は必要ならディレクトリを作り、そこに
  パスフレーズのない ed25519 の鍵を作る。Unix では所有者だけが読み書きできるようにし、標準エラーにそう示す:
  `inka auth: made the device key ~/.config/inka/device_ed25519`。秘密鍵はそこにだけ書き、送るのは公開鍵だけで
  ある。すでにある鍵は [署名](#署名) の規則のもとでそのまま使う。所有者以外が触れられる鍵、パスフレーズのある鍵、
  ed25519 でない鍵は拒否し、何も尋ねない。
- **ログイン。** inka のログイン用アプリの client id (バイナリに組み込んである) で GitHub のデバイスフローを
  行う。標準エラーに `inka auth: open https://github.com/login/device and enter the code WDJB-MJHT`、続けて
  `inka auth: waiting for the login on GitHub…` と示し、コードが入力されるか期限が切れるまで待つ。バイナリは
  秘密を持たない。GitHub のアクセストークンはこのコマンドの発行者へのリクエストに使ってメモリから消す。それも、
  GitHub が一緒に渡すリフレッシュトークンも保存しない。
- **Google でのログイン。** `--provider google` では、デバイスフローは発行者を通る。Google が求めるシークレットは
  発行者が持つ (`issuer.md` の「Google でのログイン」)。標準エラーに
  `inka auth: open https://www.google.com/device and enter the code GQVQ-JKEC`、続けて
  `inka auth: waiting for the login on Google…` と示す。レビュアー名は Google アカウントのメールアドレスで、
  Google が確かめたものでなければならない。表示名を渡さず覚えてもいなければ、表示名もメールアドレスになる。
  Google のアクセストークンも GitHub のものと同じく使って消し、発行者はほかのトークンを渡さない。発行者が
  まだ提供していなければ `error: the issuer does not offer login with Google yet; log in with GitHub` で終わる。
  端末が持つ証明書は 1 つなので、別の提供者でログインすると置き換わり、端末はそれからは別のレビュアー名で
  記録する。
- **証明書。** 発行者からチャレンジを受け取り、鍵で署名し、トークンを添えて証明書を求める。証明書は
  [署名](#署名) と同じく確かめてから `device_ed25519-cert.pub` に書き、前のものと置き換える。標準出力には、端末が
  誰として記録するかを、すべてのフロントエンドと同じ言葉で、いつまで有効かとともに示す:

  ```text
  this device records as ✓ Iwata Taro <iwata>
  the certificate is valid until 2027-01-12T09:00:00Z
  ```

- **止められた鍵。** 鍵が止められていると発行者が答えたときは、`inka auth` は鍵とその証明書を消して標準エラーに
  そう示し (`inka auth: the key SHA256:… on this device was stopped; it is removed with its certificate`)、新しい
  鍵を作り、同じトークンでその証明書を求める。ログインは 1 回で済む。
- **書き込み。** 鍵も証明書も、まずそれぞれ専用のファイルに
  すべて書いてから所定の場所に置くので、書きかけで残ることはない。途中で別の鍵が現れたときは、その上に鍵を
  置かない。証明書は空のファイル `device_ed25519-cert.pub.lock` のロックを持って置くので、2 つの inka が同時に
  置き換えても 1 つずつになる。表示名を覚えられなかっただけのときは、そのことを警告し、ログインは成り立つ。
- **表示名。** `--display-name` はその表示名を求め、証明書を書いた後に、設定ディレクトリのファイル
  `display-name` に保存して端末に覚えておく。フラグがなければ覚えている名前を求め、それもなければ、発行者は
  GitHub のアカウントのプロフィール名を、それもなければログイン名を使う。Google のアカウントではメールアドレスを
  使う。表示名は制御文字を含まない 1 から
  100 文字で、前後の空白は落とす。そうでないものは何かを尋ねる前に拒否する。プロフィール名に戻すには、
  このファイルを消す。
- **発行者と GitHub はバイナリに組み込んである**: `https://issuer.inka-project.org` と `https://github.com`。
  リリースされた inka をほかの発行者に向けることはできない。テストの発行者の鍵を信頼するビルド (テストだけが
  作る) は、変数 `INKA_ISSUER_URL` と `INKA_GITHUB_URL` が指す発行者と GitHub にだけ尋ね、ほかには尋ねない。
  そのためテストが本物に届くことはない。`inka policy accounts --online` が尋ねる GitHub の API も同じである。
  `https://api.github.com` を組み込んであり、このビルドは `INKA_GITHUB_API_URL` が指すものにだけ尋ねる。
- 失敗したときは、標準エラーに `error:` と理由を示し、終了コード 1 で終わる。コードの期限切れ
  (`` the code expired before the login; run `inka auth` again ``)、ログインの取り消し、発行者の拒否
  (`the issuer gave no certificate: it refused: …` で、発行者のメッセージを添える)、発行者に届かないとき
  である。端末の証明書はそのまま残る。

### 鍵を止める: `inka auth --stop`

なくしたり盗まれたりした端末の持ち主は、その鍵を止め、発行者がもう証明しないようにする (`issuer.md` の
「鍵を止める」)。取り消すことはできない。`inka auth --stop` は `inka auth` と同じく、GitHub で、または
`--provider google` なら Google でログインする。どの端末からでもよく、証明書は受け取らない。一覧し止めるのは、
ログインしたアカウントの鍵だけである。

- **選ぶ。** `inka auth --stop` は、アカウントで証明された鍵を番号つきで標準出力に並べる。鍵ごとに最初と最後の
  証明書の日付を示し、この端末の鍵と、止められた鍵にはそう添える:

  ```text
  the keys certified for this account:
    1. SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s  certified 2026-11-02 to 2026-12-01
    2. SHA256:K3LBypgidbV5WkMq9cGZNArW1jkUP25JwpEVtGCrsoE  certified 2026-12-14 to 2026-12-14, this device
  ```

  続けて、止める鍵の番号を標準エラーで尋ねる。何も入れなければ何も止めない。止められた鍵は選べない。
  一覧には、最初に証明された鍵から 1000 個までが並ぶ。その数に達したときはそう示し、一覧にない鍵も、
  指定すれば止められる。
- **指定する。** `inka auth --stop SHA256:…` は、一覧を出さずにその鍵を止める。
- **確かめる。** どちらでも
  `stop the key SHA256:…? It is certified no more, and this cannot be undone. Type y to stop it:` と尋ね、
  `y` のときだけ止める。`--yes` を付けると尋ねずに止める。入力が端末でないときは、フィンガープリントと `--yes` が
  要る。なければ、GitHub にも発行者にも何も尋ねる前にエラーで終わる。
- **止めた。** 標準出力に、公開ログの行とともにそう示す:
  `stopped the key SHA256:… on 2026-12-14: the issuer certifies it no more, and its stop is row 17 of the public
  log`。ほかのアカウントで証明された鍵や、どのアカウントでも証明されていない鍵は止めない:
  `` error: no key SHA256:… was certified for the account you logged in with; `inka auth --stop` lists those that
  were ``。
- **この端末の鍵。** この端末の鍵を止めると、鍵とその証明書を設定ディレクトリから消す。端末は `inka auth` が
  新しい鍵を作るまで何にも署名しない:
  `` inka auth: the key of this device and its certificate are removed; it signs nothing until `inka auth` makes
  a new key ``。
- トークンは一覧と停止に使ってメモリから消し、保存しない。その鍵がそれまでに署名した記録は変わらない。
  `inka eval --signed-by` がそれを並べる (「鍵で署名されたレコード」)。

### 更新

発行者は、ログインから 90 日経たないあいだ、GitHub なしで証明書を更新する (`issuer.md` の「更新」)。inka は
`inka review` と記録する `inka serve` の開始時、つまり端末の証明書を読むセッションの始まりに、証明書の残りが
7 日を切っていれば更新を求める:

- 発行者には 2 つのリクエストのそれぞれを 3 秒のタイムアウトで尋ねるので、セッションが長く待つことはない。
  更新した証明書は前のものと置き換えて書き、セッションはそれで署名する。何も示さず、何も尋ねない。
- 更新した証明書は、端末にある証明書が送ったものと同じときだけ書く。その間に終わったログインの証明書のほうが
  新しいので残し、セッションは端末を読み直してそれで署名する。
- 失敗したとき (ネットワークがない、発行者が止まっている、拒否された) は、手元の証明書のまま続け、それで署名
  できるので何も示さない。残りが 2 日を切ると警告する:
  `` warning: the certificate on this device expires at 2027-01-12T09:00:00Z, and it could not be renewed:
  the issuer: it could not be reached: …; `inka auth` gets a new one ``。更新を試みる間に期限が切れた証明書は
  使わない。セッションはほかの期限切れの証明書と同じく警告する ([署名](#署名))。
- ログインから 90 日以上経っているとき (証明書の `logged-in` の日による。または発行者がそう答えたとき) は
  更新せず、証明書の期限が切れるまで、そのようなセッションのたびに警告する:
  `` warning: the login of the certificate on this device is 90 days old or more, so it is not renewed, and
  it expires at 2027-01-12T09:00:00Z; run `inka auth` to log in again ``。
- ログインがいつだったかを示さない証明書 (発行者がその日を書く前に出したもの) も更新せず、期限が切れるまで、
  そのようなセッションのたびにそう示す:
  `` warning: the certificate on this device does not say when you logged in, so it is not renewed, and it
  expires at 2027-01-12T09:00:00Z; run `inka auth` to log in again ``。
- Google アカウントの証明書では、これらの警告は `inka auth` の代わりに `inka auth --provider google` を示す。
  端末が同じレビュアーとしてログインし直せるようにするためである。
- 鍵が止められていると発行者が答えたときは、証明書はまだ有効でも使わない。セッションはほかの使えない証明書と
  同じく警告し ([署名](#署名))、
  `` warning: the certificate on this device cannot sign: its key was stopped by the owner of the account, and is
  certified no more; … ``、`inka auth` が新しい鍵を作る。
- 期限が切れた証明書は更新しない。使えない証明書であり ([署名](#署名))、`inka auth` で新しいものを得る。有効な
  証明書があれば、ネットワークがなくても署名はいつもどおりできる。署名にネットワークは要らない。

## 対話的なレビュー

判断のフラグを付けない `inka review --as <reviewer>` は、ターミナルでレビューを順に進める。ここで作った
レコードの `frontend` は `review` になる。

- 対話的なレビューは、ポリシーがあってもなくても動く。レコードは、プロジェクトにポリシーが
  あるときは、ファイルにあるポリシーのバージョンのもとで書く。何を数えるかは、ポリシーの規則が決める
  (`policy-language.md`)。規則が加えるものは、それが関わるものを表示するところで示す。以下と
  「[ポリシーが除外したレコード](#ポリシーが除外したレコード)」に書く。
- セッションの途中でプロジェクトが読み込めなくなったら、セッションを終える。読み込めないプロジェクトで
  セッションが始まらないのと同じである。`inka.toml` かストアを読めないプロジェクトには、読めないものを示し、
  何も記録しない。

### セッションの開始時

- セッションは、何かを表示する前に、ソースにあって登録されていない defeater(`spec.md` の「立場」)の
  それぞれに hold を書く。名前はセッションのレビューする人、コメントは `registered from source` である。
  1 つにつき 1 行を出力する。
  `registered fiat:doubt from source: recorded a hold on it in records/alice.jsonl` である。すべてを 1 回の
  書き込みで書くか、どれも書かない。もう一度セッションを始めても、何も書き足さない。
- セッションの hold を、その defeater への `hold` 規則が除外する場合は、hold を書かない
  (`policy-language.md` の「hold」)。理由を 1 行で示す。`` did not register fiat:doubt from source: a hold of
  this session would be left out by the rule `hold doubt` (only: signed) of the policy, and would register
  nothing; a session whose hold the rule keeps registers it `` である。
- 登録されていない defeater には、それぞれ自分の hold を書く。kind とビューハッシュが同じ 2 つの
  defeater でも同じで、hold を 2 つ書き、2 行を出力する。両方があるあいだは、2 つの hold のどちらも
  両方のノードに適用される。そのため、対話的なレビューはどちらのノードでも hold を 2 つ表示し、
  それぞれについて release か abstain を選ぶ。
- 2 つの defeater のビューハッシュが同じになるのは、ハッシュが含むものがすべて等しいときだけである。
  description が同じでも `until:` が違えば、ハッシュは別になる。その場合、それぞれの hold は、自分の
  ノードにだけ適用される。
- kind とビューハッシュが同じ hold が、defeater を並べているノードを記録していれば、その defeater は
  すでに登録されている(`spec.md` の「立場」)。したがって、登録済みの defeater と kind もビューハッシュも
  同じ defeater を、あとから同じノードの下に足した場合は、すでにある hold がそれを登録している。
  次のセッションは 2 つめの hold を書かず、その defeater の行も出力しない。別のノードの下に足した
  場合は、hold を書く。
- 登録するのはセッションだけである。`inka review --list` と、コマンドラインで指定した判断は、この hold を
  書かない。記録する `inka serve`(`--as` を付けて起動したもの、または有効な証明書のある端末で `--as` なしで
  起動したもの。「署名」を参照)では、ページがセッションである。ページを開くと、ブラウザの中のコアが登録し、
  サーバーは、署名するときはそれに署名して、書く(`POST /api/sign`、`POST /api/write`)。サーバー自身は起動時に
  何も書かないので、待ち受けられなかったサーバーは何も登録しない。登録した defeater の行も、登録しなかった
  defeater の行も出力しない。登録されていない defeater はページが示す(`web-ui.md` の「レビュー面」)。
  署名するセッションは、まず登録し、
  その登録が署名されて書かれたあとの 2 回目の開始で覆う。read-only で起動した `inka serve` は何も書かず、
  登録されていない defeater を警告する。
- セッションは、登録のあとで、hold が文面によって(あるいは編集のあとに id によって)適用されていながら
  届いていない場所を覆う(`spec.md` の
  「記録」)。そのノードに、セッションのレビューする人の hold を、コメント `covers <hold> on <lister>` を付けて書き、
  それぞれについて 1 行を出力する。
  `covered fiat:twin under structure:right for hold sha256:…: recorded a hold on it in records/alice.jsonl`
  である。すべてを一緒に書くか、何も書かないかのどちらかである。もう一度始めたセッションは何も書かない。
  記録する `inka serve` では、ページが登録と同じく覆う。read-only で起動したときは何も書かず、場所ごとに
  警告する。`` warning: hold sha256:… does not cover fiat:twin under structure:right; a read-only server
  writes nothing: start `inka review`, or `inka serve` with --as and open its page, to cover it `` である。
- `inka check` は、そのような場所ごとにエラーにし、それを示す。
  `` hold sha256:… does not cover `fiat:twin` under `structure:right`: no hold names it there; start
  `inka review` to cover it `` である。
- id によってノードに適用されている hold の場所で、その文面が保存されていないものは、どのセッションも
  覆えない(`spec.md` の「記録」)。`inka check` は、代わりに人ができることを示す。
  `` hold sha256:… does not cover `fiat:leaf` under `structure:right`: no hold names it there, and the text it
  was placed on is not stored; restore that stored view, or release the hold `` である。read-only の
  サーバーも同じ言葉で警告する。先頭に `warning:` を付け、ノードと並べているノードをバッククォートで
  囲まず、セッションが覆うとは言わない。
- `inka check` は、登録されていない defeater をエラーにし、その名前を示す。
  `` defeater `doubt` is not registered: no hold names it; start `inka review` to register it `` である。
  レコードが読めないときは、どの defeater が登録されているかがわからない。その場合、check は、ストアの
  何が問題かを示して失敗する。
- 証拠がない bind は、どちらの立場でも `check` のエラーではない(`spec.md` の「立場」)。参照で
  ハッシュされるので、セッションはほかの defeater と同じくそれを登録し、登録されていなければ
  `inka check` がその名前を示す。`inka eval` は、賛成の立場のものを確立していないと報告し、反対の
  立場のものを、dismiss されるか、証拠が決着をつけるまで成り立つと報告する。

### 全体の結果を不合格にしている hold を最初に表示する

- どの対象よりも前に、全体の結果を不合格にしている hold を 1 つずつ表示する。罫線の見出しは、hold が
  置かれたノードがなくなっていれば `Hold without a target`、どこかに適用されたまま経路の 1 つを失って
  いれば `Hold that fails the overall result` である。続けて、識別子、誰がどこに置いたか、理由、適用されて
  いる場所、不合格にしている理由、置かれたときのテキストを示す。テキストが保存されていなければ、
  そのことを示す。
- 選べるのは `re[l]ease hold`、`r[e]attach hold`、`a[b]stain` である。付け直しでは、hold の立場にあって
  レコードを書けるノードを一覧し、そのうちの 1 つの id だけを受け付ける。
- レビューする人が abstain した hold については、もう尋ねない。その hold がある限り論証は合格しないので、
  セッションの最初に毎回一覧する。レビューする人が解除したのに、release がポリシーの `release` 規則を
  満たさないために適用されたままの hold も同じである。その規則とともに一覧し、ほかの人の release を待つ。
  以前の release が数えられず(規則が求める役割に就く前のものだった場合など)、いまなら規則を満たせる人は、
  コマンドラインの `--release` でもう一度解除する。
- 全体の結果を不合格にしている hold がノードに適用されたままのときも、尋ねるのはここだけで、その
  ノードではもう尋ねない。適用されたまま残っていれば、ほかの hold と同じく、そのノードの accept や
  resolved は記録しない。セッションの途中で全体の結果を不合格にするようになった hold(セッション中に
  論証が編集された場合)は、最初には尋ねていない。その hold は、適用されているノードで、ノードの hold と
  同じ選択肢で尋ねる。

### 1 つの対象の 5 つの手順

1. 局所ビューを見出しの下に出力し、判断を尋ねる。ここで、ノードに defeater を何個でも書ける。書くたびに
   局所ビューが変わるので、新しい defeater を含めてもう一度出力し、判断をもう一度尋ねる。
2. hold と abstain は、その場で記録する。
3. ノードにすでに適用されている hold を 1 つずつ、誰がどこに置いたか、理由、置かれたときのテキストと
   ともに表示する。その行の下に、release が満たしていない `release` 規則と、その hold を除外するノードの
   `hold` 規則を、`inka eval` と同じ言葉で示す(「適用されている hold」)。選べるのは `re[l]ease hold`、
   `a[b]stain`、`[t]urn into defeater` である。レビューする人が解除したのに適用されたままの hold は、
   もう尋ねない。
4. hold について選んだ内容は、次の hold を表示する前に記録する。
5. accept と resolved は、ノードを止める hold が適用されたまま残っていないときに記録する。ノードの `hold`
   規則が除外した hold は、そこでは何も止めないので、記録を妨げない。止める hold が残っていれば何も
   記録せず、そのことを示す。`no accept recorded: 1 hold remains on fiat:leaf` である。これは失敗では
   ない。セッションは続き、終了コードは 0 である。このときは何も書かないので、そう判断する前に
   プロジェクトをもう一度読む。対象の hold が表示したものと変わっていれば(ほかの人が解除した場合
   など)、対象をもう一度表示する。
   手順 3 で hold を defeater に変えた場合、局所ビューは
   画面に表示されていたものではなくなっている。新しい defeater を含めてもう一度出力し、まず判断を
   もう一度尋ねる。それまでの判断が何であっても、判断していなくても同じである。そのとき選んだ判断を、
   そのとき出力したビューに記録する。ノードに残っている hold は、そのあとに続く。

- 見出しは、何番目か、対象、立場、状態を示す。`── [1/3] fiat:leaf ── pro ── not accepted ──` である。
  立場は言葉で示し、色はそれを繰り返すだけである。状態はキューの状態で、`web-ui.md` の名前で示す。
  not accepted、changed since accepted、accepted by others、on hold である。`inka review --list` の節の
  見出しも同じ名前を使う。受け入れが適用されるポリシーの規則を満たしていない対象は、適用されるすべての規則が
  残す受け入れを現在の内容に対して持っていない、すべてのレビューする人にとって accepted by others であり、
  持っている人のキューには入らない。`fresh` などのフィルタに受け入れを除外された人は、もう一度尋ねられる
  (`web-ui.md` の「レビュー面」を参照)。見出しの下には、状態の説明のあとに、満たしていない規則を
  1 行ずつ、`inka eval` と同じ言葉で示す。
  `` the acceptances do not meet the rule `accept leaf` of the policy `` である。
- bind は、証拠がないことだけでは blocked にならない。ほかの点で判断できる bind(立場があり、
  `until:` を過ぎていない bind)は、ほかと同じ対象であり、見出しは状態のあとにそのことを示す。
  `── [2/3] bind:contrary ── con ── on hold ── evidence not there ──` である。見出しの下の 1 行が、
  blocked の理由と同じ言葉で、その理由を示す。`` no imported test evidence provides `t::contrary` `` である。
  `inka review --list` も、対象の行の下に同じことを示す。`` evidence not there: no imported test evidence
  provides `t::contrary` `` である。
- 証拠を取り込んでいる `test` の bind は、`test: "<test-id>"` の下に、テストの契約本文を `body` という
  題の枠に入れて全文示す。改行とインデントを保つ。タブは空白 4 つにし、端末より広い行は切らずに折り返す。
  CRLF で終わる行は、インターフェースハッシュと同じく、LF で終わる行と同じに扱う。それ以外の CR は
  `<U+000D>` と描く(前述「基盤」節)。
- 取り込んだ証拠のどれもテストを持たない bind は、理由を示すどこでも、次の 2 通りのどちらかで示す。
  テストを含まない証拠を取り込んでいるときは `` no imported test evidence provides `t::shown` ``、
  `[evidence]` 節がファイルを指定していないときは
  `` the project imports no test evidence: nothing provides `t::shown` `` である(`test-evidence.md`)。
- blocked の対象は、`inka review --list` と walk の冒頭の一覧に、blocked になっている理由をすべて、最初の
  理由の下に 1 行に 1 つずつ、どちらの立場でもないことを先に、そのあとを `inka eval` と同じ順(過ぎた期限、証拠)で示し、
  最後の理由のあとに hold を記録した人を示す。veriq の証拠による bind も、ほかと同じく、期限を
  証拠より先に示す。その bind はレコードを受け取るので、それを取り上げるのは期限だからである。
  期限を過ぎると、その bind への dismiss は数えられなくなる。`inka eval` も、この 2 つを同じ順で示す。
  `--all` の walk には冒頭の一覧がなく、blocked の対象は walk しないので、そこには理由を示さない。理由は
  `inka review --list` が示す。手順 5 で blocked と分かった対象は、どちらの場合も、理由とともに、いまは
  判断できないと示す。
- 判断での `[s]kip` は、いまは判断しないことを意味する。ノードの hold は、その場合も 1 つずつ表示し、
  それぞれも skip できる。`[q]uit` は、それを表示しているどのプロンプトでもセッションを終える。
- 手順 5 は、hold を処理したあとのプロジェクトでの対象について行う。そのときまでに対象が論証から
  なくなっているか、ブロックされている(`until:` を過ぎた)ときは、受け入れを記録せず、そのことを示す。
  `no accept recorded: fiat:leaf is no longer in the argument` のようになる。これは失敗ではない。
  その対象の hold について記録した内容は残る。
- 手順 2 で自分が置いたばかりの hold は、すでにあった hold ではないので、手順 3 では表示しない。自分が
  abstain した hold も、解除されるまでは、ノードのテキストが変わったあとでも表示しない。
- レビューする人が以前のバージョンを受け入れていた対象は、変わったところとともに表示する。局所ビューの下に、
  ビューハッシュが含むすべてについて、項目ごとに示す。変わった項目にはそれぞれの見出しを付け、変わって
  いない項目は出力しない。
  - `description:` — 受け入れた description と現在の description を行ごとに並べる。なくなった行には `-`、
    新しい行には `+` を付け、残った行にはどちらも付けない。違いのある行が多すぎて比べられない
    ときは比べず、そのことと、それぞれの行数を 1 行で示す。
  - `until:` と `promote:` — 以前の値と現在の値を示す。指定がなければ `none` である。
    `until: was M0, is now M1` のようになる。名前が `none` であるフェーズは引用符で囲み、期限がない
    場合と区別する。``until: was none, is now `none` `` のようになる。
  - `` comment on the block: `` と `` comment on `supporters:`: `` — それぞれの場所のコメントを、
    description と同じく行ごとに並べる。
  - `supporters:` と `defeaters:` — なくなった項目に `-`、新しい項目に `+` を付ける。新しい項目は、種別と
    id、テキストの先頭、コメントがあればコメントとともに示す。
    `+ fiat:extra "the extra is given" (comment: new)` のようになる。なくなった項目は、テキストだけで
    示す。保存したビューは、並べていたノードのテキストを持ち、id は持たないからである。テキストか
    コメントを編集した項目は、なくなった項目 1 つと新しい項目 1 つになる。
  - `interface hash:` — bind について、以前のハッシュと現在のハッシュを示す。
  - `items:` — 対象が届く用語・図・表。変わった項目を種類と表示名で挙げ、その下に、変わったものを
    それぞれ示す。`body:` と `comment:` は description と同じく行ごとに並べ、ファイルが変わった図では
    `image: was sha256:…, is now sha256:…` と示す。保存したビューは項目の id を持たないので、項目は
    変わらなかったもので見つける。まず種類と表示名が同じものを組にし、それで組にならなかった項目の中では、
    表の同じ位置にある同じ種類のものを組にする。後者は `` term "power bus", named "bus" before: `` のように示す。どちらもない項目は、
    なくなったものに `-`、新しいものに `+` を付けて、種類と表示名で示す。項目は変わらず、description が
    参照する位置だけが変わったときは、`the references to them changed` と 1 行で示す。
- 対象の局所ビューの最後に、対象が届く項目を `items:` の下に示す。description が参照する用語・図・表と、
  それらの本文が参照するものを、1 回ずつ、ビューハッシュが番号を付ける順に並べる(`spec.md`「ハッシュ」)。
  それぞれを枠に入れ、上の辺に種類、id、表示名を書き、項目へのコメントをその上に、本文を枠の中に全文で
  示す。本文は description やテストの契約本文と同じく契約内容なので、端末より長い行は折り返し、切り
  捨てない。本文はテキストとして出力する: `table` の行は書かれたとおりの行で、それぞれ `|` を持ち、表は
  描画しない。項目を参照しない対象には `items:` がない。
  - 端末は画像を表示しない。図の枠の下の部分に、プロジェクトルートからのファイルとメディアタイプ、
    受け入れが結び付くバイト列のダイジェスト、そして
    `the image is not shown in a terminal: open the file to see what you judge` の行を示す。Web UI は
    画像を表示するまで受け入れを止めるが(`web-ui.md`「契約テキスト」)、walk は止めない。見たかどうかを
    知る手段がないからである。
  - 一覧(`--list`)は対象を挙げるだけで内容を表示せず、コマンドラインで指定した判断も局所ビューを
    表示しない。どちらも項目を表示しない。
- 判断は、画面に表示されていた局所ビューに、表示されていた立場のままであるときにだけ記録する。
  ビューハッシュは立場を含まず、受け入れが accept になるか resolved になるかは立場で決まるからである。
  そのあとでプロジェクトが変わっていれば(編集、またはほかの人が書いたレコード)、何も記録せず、
  そのことを示し、対象を現在の内容でもう一度表示する。これは失敗ではない。

### 言葉とキー

1 つのキーは、どこで表示しても同じ意味を持つ。

| 操作 | 表示 | キー |
| --- | --- | --- |
| Accept | `[a]ccept` | `a` |
| Mark resolved | `mark [r]esolved` | `r` |
| Not resolved | `[n]ot resolved` | `n` |
| Place hold | `place [h]old` | `h` |
| Abstain | `a[b]stain` | `b` |
| Release hold | `re[l]ease hold` | `l` |
| Reattach hold | `r[e]attach hold` | `e` |
| Change decision | `[c]hange decision` | `c` |
| Raise defeater | `raise [d]efeater` | `d` |
| Answer defeater | `answer [d]efeater` | `d` |
| Turn into defeater | `[t]urn into defeater` | `t` |
| Dismiss | `d[i]smiss` | `i` |
| フェーズまでの Accept | `accept [u]ntil a phase` | `u` |
| フェーズまでの Mark resolved | `resolved [u]ntil a phase` | `u` |
| フェーズまでの Dismiss | `dismiss [u]ntil a phase` | `u` |
| hold を署名し直す | `si[g]n` | `g` |
| (次へ進む) | `[s]kip` | `s` |
| (セッションを終える) | `[q]uit` | `q` |

| 場面 | 表示する操作 |
| --- | --- |
| 全体の結果を不合格にしている hold | `re[l]ease hold  r[e]attach hold  a[b]stain  [s]kip  [q]uit` |
| 賛成の立場のノード | `[a]ccept`、`place [h]old`、`a[b]stain`、`raise [d]efeater` |
| 反対の立場で、何も並べておらず、bind でもないノード | `place [h]old`、`a[b]stain`、`answer [d]efeater` |
| 反対の立場で、何かを並べているノード、または bind | `mark [r]esolved`、`[n]ot resolved`、`a[b]stain`、`answer [d]efeater` |
| 賛成の立場で、証拠がない bind | `place [h]old`、`a[b]stain`、`raise [d]efeater` |
| 反対の立場で、証拠がない bind | `place [h]old`、`a[b]stain`、`d[i]smiss`、`answer [d]efeater` |
| ノードに適用されている hold | `re[l]ease hold`、`a[b]stain`、`[t]urn into defeater` |
| レビューする人が現在の内容をすでに判断した対象 | `[c]hange decision` と、`raise [d]efeater` か `answer [d]efeater` |
| `--sign-holds` で示す署名のない hold | `si[g]n  [s]kip  [q]uit` |

証拠がない bind では、その立場の、証拠がない bind の行が、その立場のほかのノードの行の代わりになる。
立場によらない行は、ほかのノードと同じく当てはまる。レビューする人が現在の内容をすでに判断した bind
(`--all` で辿る、dismiss した bind を含む)は、まず `[c]hange decision` を表示し、Change decision は
その bind の行の言葉を表示する。

選択肢を表示するプロンプトでは、どれも最後に `[s]kip` と `[q]uit` が続く。たとえば
`[a]ccept  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit >` である。

フェーズのあるプロジェクトでは、Accept、Mark resolved、Dismiss を受け取るノードの行に、その言葉のすぐ
あとにキーがもう 1 つ出る。`accept [u]ntil a phase`、`resolved [u]ntil a phase`、`dismiss [u]ntil a phase`
のどれかで、たとえば
`[a]ccept  accept [u]ntil a phase  place [h]old  a[b]stain  raise [d]efeater  [s]kip  [q]uit >` である。
フェーズのないプロジェクトにはこのキーを出さず、プロンプトは上のとおりである。

- 入力を求めるプロンプト(コメント、付け直す先のノード、defeater の id、テキスト、フェーズ)は、キーを
  表示しない。そこで入力した `q` は、入力した文字として扱う。空行の意味は、プロンプトによって違う。
  - 必須のコメントは、必要な理由(`a release must say why` など)を示して、もう一度尋ねる。この
    プロンプトを終えるのは入力の終わりだけで、そのときは `no comment given; skipped` と示す。
  - 付け直す先のノードと defeater の id は、空行で取り消しになり、そのことを示す。
    `no node given; skipped`、`no id given; skipped` である。
  - defeater のテキストは空行で終わり、フェーズは空行で「なし」になる。

  答えなしで終わったプロンプトについては、何も記録しない。

- Not resolved は hold を記録する。Place hold も同じである。どちらも理由を尋ねる。
- Dismiss は、hold と同じくすぐに `dismiss` を記録し、理由を尋ねる。`a dismissal must say why` である。
  dismiss が数えられるのは、ノードに適用されている hold がなくなってからである。
- `u` は、そのノードで `a`、`r`、`i` が記録するものを、フェーズまでという留保を付けて記録する。
  レビューする人自身の `until` である(`spec.md` の「評価の意味論」)。まずフェーズを尋ねる。
  尋ね方は defeater の `until:` と同じで、現在フェーズ以降のフェーズを、「なし」を先頭にして番号とともに
  並べる。`until: [0] none  [1] EM  [2] FM` のあとに `until (a number; none when empty) >` が続く。空行と
  `0` は「なし」で、そのときのレコードは `a`、`r`、`i` が作るものと同じである。レコードはフェーズの名前を
  そのまま持つので、論証の `until:` には書けない名前のフェーズも並べる。このプロンプトで入力が終わったら、
  何も記録しない。そのあとは `a`、`r`、`i` のあとと同じである。必要なら理由を尋ね、ノードの hold を
  順に示し、レコードを書いて、フェーズとともに確認する。`recorded accept of fiat:leaf until FM` である。
- レビューする人が現在の内容をすでに判断した対象は、その判断とともに表示する。
  `your judgement: accept` である。`until` を持つ判断なら `your judgement: accept until FM` である。
  選べるのは Change decision で、ノードの場面の言葉を表示し、理由を尋ねる。

### defeater を書く

- 賛成の立場のノードでの Raise defeater と、反対の立場のノードでの Answer defeater は、場面ごとの言葉で
  呼ぶ 1 つの操作である。新しいブロックの id、テキスト(複数行で、空行で終わる)、`until:` のフェーズを
  尋ねる。それ以外は尋ねない。ブロックは `fiat` である。
- フェーズは入力せず、選ぶ。過ぎた期限は期限にならないので、プロジェクトがすでに過ぎたフェーズは
  一覧に出さず、一覧の前の 1 行でその名前を示す。
  `` not offered, since the project is past them: `M0` `` である。現在のフェーズ以降を、なしを先頭に
  して順に、番号を付けて一覧する。
  `until: [0] none  [1] BBM  [2] EM  [3] FM` のようになる。プロンプト
  `until (a number; none when empty) >` は、その番号の 1 つを受け付ける。空行は、なしである。
  それ以外は受け付けず、もう一度尋ねる。したがって、プロジェクトにないフェーズは指定できない。
  `until:` に書けない名前のフェーズ(`inka.toml` は、空白を含む名前のように、論証の文法が受け付けない
  名前も受け付ける)は一覧に出さず、一覧の前の 1 行でその名前を示す。出せるフェーズが 1 つもない
  プロジェクトでは尋ねない。
- defeater の入力中(id、テキスト、フェーズ)に入力が終わった場合、それは答えではない。defeater を
  書かず、そのことを示す。空の id も同じように
  取り消しになる。ノードに対する defeater を取り消したときは、判断なしとして扱い、skip のあとと同じく
  ノードの hold に進む。hold からの defeater を取り消したときは、hold はそのまま残り、その hold を
  skip したときと同じく、次へ進む。
- hold での Turn into defeater も同じことを尋ねる。別のテキストを入力しなければ、hold のコメントが
  テキストになる。`{$` か `{@` を含むコメントは、テキストとして使わない。コメントはただの文字列だが、ブロックの
  テキストでは `{$name}` が値の名前として、`{@id}` が項目への参照として読まれるので、defeater の内容が hold の内容と変わってしまう
  からである。対話的なレビューはそのことを示し、テキストは入力してもらう。defeater は、hold を表示しているノードに、レビューする人に表示した状態のまま書く。
  hold を defeater に変えられるのは、その hold が適用されているノードだけである。
- 新しいブロックは、反論する相手のブロックの直後に書き、その id を相手のブロックの `defeaters:` に
  加える。`inka fmt` の形に整えるのは、新しいブロックとそのプロパティだけである。ファイルのほかの部分は
  変えないので、正規の形だったファイルは正規の形のままである。
- 新しい defeater へのレビューする人の hold を、コメント `raised in review` で、同じ手順の中で記録する。
  hold から書いた defeater では、その hold も同じ手順の中で解除する。release のコメントは
  `turned into defeater <id>` である。
- ソースとレコードは、条件付きの 1 回の書き込みで書く。ソース、保存するビュー、レコードの順である。
  この書き込みが保証すること(読んだ内容を条件にする、途中で失敗したら元に戻す、成功したら永続して
  いる)と、その範囲の外にあることは、`spec.md` の「プロジェクト構成」の「作業ツリーへの書き込み」に
  書いてある。失敗して元に戻ったあとは、ソースもレコードも元のままで、対話的なレビューは、何も
  書かなかったことを示す。
- 失敗した書き込みを戻しきれなかったときは、エラーが、残ったファイルそれぞれの名前と残り方を示す。
  この書き込みの内容のまま残った、そのあいだにほかのものが変えた、読めなかった、のどれかである。
  対話的なレビューは注記を足す。注記は、ソースについて、エラーが確かめたことだけを述べる。
  - レコードのストアの外のファイルが残っていなければ、ソースは元に戻っていて、defeater はソースに
    ない。残ったのが保存ビューだけなら、defeater を書くもとにしようとした hold はそのまま適用されて
    いて、変換、または defeater の作成を、もう一度試せる。それらのビューについては、注記は何も
    主張しない。レコードが指していることはありうる。ストアが正しいかどうかは `inka check` が示す。
    レコードのファイルが残っているときは、この操作のレコード(hold の release を含む)がストアに
    あるかもしれない。そのため、注記は hold が適用されたままだとは言わない。もう一度試す前に
    `inka review --list` で hold がまだ適用されているかを確かめるように伝える。解除されていた場合は、
    代わりになるはずだった defeater がないので、元の理由でノードに hold を置き直すように伝える。
    通常の作成では、あるかもしれないレコードは defeater への hold である。それは対象のない hold として
    表示されるので、解除する。
  - ソースが、書き込んだ内容のまま残っていれば、defeater はソースにある。レコードはない。ただし、
    レコードのファイルも残っているときは、レコードがストアにあるかどうかはわからないと述べる。
  - ソースがほかのものに変えられたか、読めなかったときは、defeater がソースにあるかどうかは
    わからないと述べ、ソースを見るように伝える。defeater があるか、それが、反論する先のノードの
    `defeaters:` に並んでいるかを見る。
- defeater がソースにあるかもしれないときは、そのあとの手順は条件付きで、順序が決まっている。注記は、
  それぞれのコマンドを、セッションのプロジェクトとレビューする人を付けて
  (`--path <project> --as <name>`)示す。ほかのプロジェクトに対して実行されないようにするためである。`inka check` を実行する。`inka review` を始める
  (登録されていない defeater を登録する)。`inka review --list` で、新しい defeater に hold が適用されて
  いることを確かめ、なければ手で置く。そのあとではじめて、defeater を書くもとにしようとした hold を、
  理由を付けて解除する。解除が最初の手順になることはない。同じノードの下にある、kind と
  ビューハッシュが同じ defeater は、すでに登録済みと数えられる(解除済みの hold によっても)ので、
  セッションが新しい defeater に hold を置くとは限らず、`inka check` がそれを名指しするとも限らない
  からである。defeater に hold が適用される前に古い hold を解除すると、その異議を止めるものが
  なくなる。クラッシュのあとも同じ状態になるが、そのときは何も示されない。
- 出力は `wrote defeater fiat:<id> on <kind>:<id>` と、レコードごとの 1 行である。
- 入力したとおりには書けない defeater(id がすでに使われている、識別子でない)は、何も書かず、そのことを
  示す。これは失敗ではなく、対象をもう一度表示する。hold から書こうとした場合も、対象をもう一度表示し、
  判断をもう一度尋ね、そのあとに hold とその選択肢を表示する。実行して記録されなかった変換のあとは、
  途中でプロジェクトが変わった場合も含めて、いつもこうなる。実行する前に取り消した変換は、これに
  含まれない。プロジェクトのフェーズでない `until:` と、書けない
  名前の `until:` は、この対話的なレビュー以外からの要求のために、core が引き続き拒否する。

### `--all` ですべての対象を辿る

- `--all` がなければ、辿るのは、レビューする人の判断をまだ受け付ける対象である。未受け入れ、受け入れ後に変更あり、ほかの
  人が受け入れたもの、そして hold があって、その hold をレビューする人が解除も abstain もしていないものである。
- `inka review --all` は、レコードを書けるすべてのノードを、レビューの順に辿る。レビューする人がすでに
  判断したものも含む。blocked の対象(期限を過ぎた対象、またはどちらの立場でもない対象)は含まない。
  セッションの途中で blocked になった対象も、判断を尋ねない。レビューする人のキューにない対象は、そのノードのステータスの下に表示する。
- `--all` で辿っているあいだに書いた defeater は、辿りはじめたときにはなかった対象である。次に、
  そのあとに続くはずだった対象より先に辿る。対話的なレビューは、過ぎた期限を選ばせないので、最初から
  blocked になる defeater を書かない。コアは、過ぎた期限を指定されれば受け付ける(プロジェクトの
  フェーズではあるため)。その defeater は blocked になり、対象にはならない。

## hold を署名し直す

`inka review --sign-holds` は、署名のない hold を 1 つずつ示し、端末の証明書を持つ人が、署名のある hold として
引き受けられるようにする(`spec.md` の「本人確認」の「署名し直し」)。書くレコードの `frontend` の値は
`review` である。

- 署名には端末の証明書(「署名」)だけを使う。有効な証明書がなければ、プロジェクトを読む前にエラーにし、
  何も書かない:
  `` error: --sign-holds signs with the certificate on this device, and there is none; nothing is written;
  `inka auth` gets a certificate ``。使えない証明書は、`there is none` の代わりに理由とともに示す。たとえば
  `and it cannot sign: the certificate expired at 2026-12-08T00:00:00Z` である。`--as` はほかと同じく証明書の
  名前を繰り返すことしかできず、別の名前は「署名」のエラーで拒否する。
- 受け付けるのは `--as` と `--path` だけで、`inka review` のほかのフラグは受け付けない。`--list`、`--all`、
  `--tag`、判断のフラグを一緒に指定すると、使い方のエラーになる。
- 対話的なレビューと同じく、端末からしか尋ねない。パイプからの入力は拒否し、何も書かない。開始時の登録も
  被覆もしない。書くのは、選ばれた hold だけである。
- 示すのは、有効な release で終わらない、署名のない hold である。release は署名があるときに有効である。
  署名のない release は、署名のないレコードを数える場合でも、ここでは hold を解除したものとして扱わない。
  有効な release が hold を終わらせるのは、その hold へのポリシーの `release` 規則を、それぞれのフィルタを
  通したうえですべて満たすときであり、規則がなければ 1 つあるときである。そのため、署名のある release が、
  規則が認めないレビューする人のものだけの hold や、規則が除外するフロントエンドで作成されたものだけの hold
  は示す。署名した人がすでに署名し直した hold、つまり同じレビューする人(レビューする人の
  名前、プロバイダー、アカウントが同じ)の、下の 6 つのフィールドが同じ署名のある hold があるものは、その人には
  もう示さない。ほかのレビューする人には示す。accept、resolved、dismiss、release、abstain は決して示さない。
  hold を示す順は、レコードの保存先の順である。ファイルごとに、各ファイルの行の順に示す。
- 最初の hold の前に一度だけ、署名すると、その hold を署名した人自身の判断として引き受けることになると示す:
  `Signing a hold takes it on as your own judgement, as ✓ Iwata Taro <iwata>: the name an unsigned hold was
  recorded under cannot be verified.`
- hold は 1 つずつ、示す hold のうち何番目かを書いた罫線の下に示す。続けて、識別子と置かれた対象、記録された
  名前(どのフロントエンドとも同じ言葉)、コメント、置かれたときの保存された局所ビューを示す:

  ```text
  ── [1/2] Unsigned hold ──────────────────────────────────────
    sha256:8375… on fiat:leaf
    recorded by ? sato on the command line
    comment: not given yet
    the local view it was placed on, as records/views/4205….json holds it:
      ╭────────────────╮
      │ taken as given │
      ╰────────────────╯

  si[g]n  [s]kip  [q]uit >
  ```

- 示すビューは、hold がビューハッシュで指すファイル `records/views/<hash>.json` のものであり、ノードの現在の
  文章ではない。説明を枠に入れ、続けて `until:` と `promote:`、`supporters:` と `defeaters:` の各項目
  (項目ごとの枠に入れて)、bind のインターフェースハッシュか、取り込まれていない証拠の参照を示す。ビューが
  持つコメントは、対話的なレビューと同じく、すべてその対象の上に示す。ブロックへのコメント、各プロパティ
  (`until:`、`promote:`、`supporters:`、`defeaters:`、`test:`、`veriq:`)へのコメント、各項目へのコメントである。
  ビューハッシュはそのどれも含むので、どれも署名する内容の一部である。ファイルがなければそのことを示し、
  その場合も署名できる:
  `the local view it was placed on is not stored: records/views/<hash>.json is not there`。
- 選べるのは `si[g]n`、`[s]kip`、`[q]uit` である。`s` はどこでも skip なので、署名には `g` を使う。
- Sign は、署名のない hold と `target`・`view_hash`・`side`・`comment`・`ancestors`・`tags` が同じで、
  証明書のレビューする人として署名した hold を 1 つ、ほかの判断と同じ条件付きの書き込みで追記し、
  `recorded hold of fiat:leaf in records/iwata.jsonl` と示す。もとからある行は、署名のない hold も含めて
  すべてそのままで、保存された局所ビューは書かない。署名のない hold も適用されたままであり、別に解除する。
- skip した hold は、そのセッションではもう示さない。次のセッションではまた示す。Quit はセッションを終える。
- hold を示したあとでレコードが変わっていれば(たとえば、その hold の署名のある release が書かれた場合)、
  何も書かず、そのことを示し、現在のレコードで示すものを示し直す。これは失敗ではない。それ以外の拒否は
  エラーで、セッションは次の hold に進む。
- 示す hold がなくなると、署名した数と、まだ示される署名のない hold(skip したもの)の数を示して終える:
  `holds signed: 1; no unsigned hold is left to sign`、または
  `holds signed: 0; 2 unsigned holds are left to sign`。Quit でも同じ行で終える。最初から示すものがなければ
  `no unsigned hold to sign` と示す。選んだ hold が記録されなかったとき以外は、0 で終了する。もう一度
  始めたセッションは、署名し直した hold を示さない。

## 適用されている hold

hold は、置かれたノードがどうなっても、解除されるまで残る。そのため、hold を一覧するコマンドは、適用されて
いる hold をすべて一覧する。

- `inka eval` は、適用されている hold を `holds:` の下に 1 行ずつ出力する。識別子、誰がどこに置いたか、
  理由、括弧の中に適用されているノードである。その下に字下げして、release が満たしていない `release`
  規則ごとに `` the releases do not meet the rule `release *` of the policy `` を、除外されたノードごとに
  `` on leaf: left out by the rule `hold * #power` of the policy: it stops nothing here `` を 1 行ずつ
  出力する。全体の結果を不合格にしている hold は、
  `holds that fail the overall result:` の下に、不合格にしている理由とともにもう一度出力する。
- `inka review --list` は、キューのあとの `Holds in force (N)` の下に、同じ形で出力する。全体の結果を
  不合格にしている hold は、別の節 `Holds that fail the overall result (N)` に出力し、最初の節には
  含めない。要約の行はその数を示す。
- 置かれたノードが論証からなくなった hold は、どこに一覧するときも「宛先を失った hold」と呼び、いま
  適用されているノードとともに示す。`(hold without a target, in force on branch)` である。
- 全体の結果を不合格にしている hold は、解除されるか付け直されるまで、どちらのコマンドでも一覧に残る。
  レビューする人が abstain したあとも同じである。

### プログラムのための出力

`inka eval --json` は、適用されている hold を `holds` として出力する。hold 1 つにつき 1 つの要素を持つ
配列で、hold が 1 つもなければこのキーを出力しない。解除された hold の要素はない。複数のノードに適用されて
いる hold の要素は 1 つで、そのすべてのノードを示す。

| キー | 値 |
| --- | --- |
| `id` | hold のレコードの識別子。`sha256:` と 16 進 64 桁で、release はこれで hold を指定する |
| `target` | 記録したときに置かれた対象。`<kind>:<id>` |
| `view_hash` | 置かれた局所ビューのハッシュ |
| `by` | 置いた人と、置いたフロントエンド。`reviewer`、`display_name`、`frontend`(「基盤」を参照) |
| `comment` | 理由。レビューする人から、論証を書く人への指示である |
| `tags` | hold を記録したときにノードが持っていたタグ |
| `in_force_on` | いま適用されているノードの id。論証の順に並ぶ。1 つもなければ空である |
| `lost_at` | 経路の 1 つを失った、記録上のノードの id |
| `fails` | 全体の結果を不合格にしているか |
| `left_out_on` | `in_force_on` のうち何も止めていないノードごとに、除外した `hold` 規則の見出しとともに `{"node", "rules"}`。なければ省く |
| `unmet` | release が満たしていない `release` 規則の見出し。hold を指す release がなければ省く |
| `without_target` | 置かれたノードが論証からなくなっているか |
| `text` | hold を置いたときの局所ビュー。レコードの隣に保存したビューを、保存した形のまま出力する。保存されていなければ `null` |

## ポリシーが除外したレコード

規則のフィルタ(`only:`)は、その規則のもとで数えるものからレコードを除外する(`policy-language.md`、
フィルタ)。レビューする人が自分の受理に付けた `until` も、ポリシーの現在フェーズがそのフェーズを過ぎると、
その受理を除外する(`spec.md` の「評価の意味論」)。`inka eval` と `inka review` は、何も黙って落とさないように除外した数を示し、`--verbose` を
付けるとそれぞれを理由とともに並べる。

- レコードは、除外されたノードごとに 1 つ、release なら指している hold について 1 つと数える。数えるのは、
  ノードに適用される `accept` 規則や `resolved` 規則のフィルタが除外した受理、適用されているノードの
  `hold` 規則が除外した hold、適用されている hold の `release` 規則のフィルタが除外した release である。
  ある規則が除外し、別の規則が残すレコードも、除外した規則とともに数える。受理は、そのノードにほかに何が
  あっても数える。適用されている hold があっても、期限が過ぎていても同じである。終わった hold の release
  は数えない。
- 自身の `until` によって除外された受理(accept、resolved、dismiss)は、それが数えられるはずのノードごとに
  1 つと数え、そのノードで規則が除外したものより前に並べる。どの規則のもとでも数えないので、規則は
  示さない。理由は、その `until` と現在フェーズである。
  `` accept by ? bob in inka review on cell: left out by its own until:M1: the current phase `M2` is past it ``
  である。ポリシーにないフェーズを指すものは
  `` …: left out by its own until:M9: the `phases` of the policy does not list it, and the current phase is
  `M2` `` となる。これらは、ポリシーのないプロジェクトでも、同じ行の下に示す。そのようなプロジェクトには
  フェーズがないので、そこで `until` を持つレコード(手で書かれたものか、ポリシーを外す前に書かれたもの)は
  `…: left out by its own until:M1: the project has no phases` となる。
- `--verbose` がなければ、blame と hold のあとの 1 行で数を示す。
  `records left out by the policy: 3 (--verbose lists them)` である。1 つもなければ何も示さない。
- `--verbose` を付けると、その行は `records left out by the policy: 3` となり、続けて各レコードを 1 行ずつ
  字下げして並べる。何のレコードか、誰がどこで記録したか、除外されたノードか指している hold、そこで除外した
  各規則と通らなかったフィルタである。規則が 2 つあればセミコロンで区切る。

  ```text
  records left out by the policy: 2
    accept by ? bob in inka review on cell: left out by the rule `accept fiat *` of the policy: not frontend(browser), signed
    release by ? dave on the command line of hold sha256:…: left out by the rule `release *` of the policy: not signed
  ```

- 受理と hold は論証の順にノードごとに並べ、release はそのあとに hold を記録した順に並べる。
- `inka review --list` は hold のあとに同じことを示す。`--verbose` がなければ上の 1 行、付ければ
  `Records left out by the policy (N)` という独立した節に、`inka eval --verbose` と同じ形で各レコードを並べる。
- 対話的なレビューは、開始時に最初の対象の前で、終了時に `decisions recorded: …` のあとで、もう一度、
  その 1 行を、`--verbose` を付ければ一覧を示す。終了時のものは、セッションが最後に読んだ
  プロジェクトについてのものである。セッションはレコードを書くたびに読み直すので、そのセッションで書いた
  レコードも数に入る。
- `--verbose` は `inka eval` と、`inka review` の一覧か対話的なレビューと組み合わせる。判断のフラグ、
  `--sign-holds`、`--signed-by` と組み合わせるのは、使い方の誤りである。
- `inka eval --json` は、`--verbose` の有無によらず、除外したレコードをすべて `left_out` として出力する。
  1 つもなければこのキーを出力しない。各要素は次のオブジェクトである。

| キー | 値 |
| --- | --- |
| `id` | レコードの識別子 |
| `label` | 何を述べるレコードか。`accept`、`resolved`、`dismiss`、`release`、`hold` |
| `by` | 記録した人と、記録したフロントエンド。`reviewer`、`display_name`、`frontend`(「基盤」を参照) |
| `target` | 記録したときの対象。`<kind>:<id>` |
| `node` | 除外されたノード。release では省く |
| `hold` | release が指している hold の識別子。release 以外では省く |
| `rules` | そこで除外した各規則。ファイルの順に、見出しと通らなかったフィルタを `{"rule", "filters"}` で示す |
| `until` | 自身の `until` によって除外された理由。`{"phase", "current", "listed"}`。ほかのレコードでは省く |

自身の `until` によって除外されたレコードでは、`rules` は `[]` である。`until` の `phase` はレコードが指している
フェーズ、`current` は現在フェーズ(フェーズのないプロジェクトでは `null`)である。`listed` は、指している
フェーズがポリシーの `phases` にあるかどうかで、現在フェーズがそれを過ぎているときは `true`、フェーズの位置を
決められないときは `false` である。

## 受け入れられていないポリシー

ファイルにあるポリシーのバージョンが正式でないあいだ(`policy-language.md`、ポリシーのレビュー)、
`inka eval` はそのポリシーで計算したうえで、ポリシーが受け入れられていないことを示し、失敗する。ノードが
どうであっても、論証は成立していない。

- 報告は、件数のあと、blame の前に置く。最初の行はファイルにあるバージョンを示す。続いて、そのバージョンの部分への受け入れが
  置き換えるバージョンとして示しているバージョンごとに、受け入れが足りない部分を並べる。各部分には、そのバージョンの
  `accept policy` 規則のうち受け入れが満たしていないものを付ける。部分に規則がなく、誰も受け入れていなければ
  `no acceptance` とする。そのうちの 1 つが `eval-clean` を求めていて、その規則が数える受け入れが記録されて
  いないときは、`current` の行が続く。`` …; `eval-clean` is not met: no acceptance of it is recorded yet,
  and one is recorded only while the evaluation passes `` である。最初のバージョンとやり直しは何も置き換えないので、`under no policy` として並べる。最後に、
  部分に適用中の hold を並べる。

  ```text
  established 4/4
  the policy is not accepted: its version sha256:… is not formal
    to replace sha256:…, acceptances are missing of:
      role:chief: the acceptances do not meet the rule `accept policy` of that version
      current: no acceptance
    list: on hold by ? erin in inka review: a rule is missing
  ```

- 並べるのは、レコードが示しているものだけで、レコードの順に並べる。バージョンを提案することはない。バージョンを並べるのは、
  部分への受け入れがそのバージョンを示し、そのバージョンがその部分をそのハッシュで持たないときである。`under no policy` を
  並べるのは、バージョンを示さない受け入れが、正式なバージョンのどれもそのハッシュで持たない部分にあるときである。
  バージョンを示す受け入れがまだないあいだは、一覧の代わりにそのことを示す。

  ```text
  the policy is not accepted: its version sha256:… is not formal
    no acceptance of a part names a version to replace yet
  ```

- 示されたバージョンがそれ自身正式でなければ、そのバージョンは置き換えられない。報告はそのことを、そのバージョンを正式に
  させない hold とともに示し、足りないものは示さない。そのバージョン自身の部分への hold を先に示す。hold は、
  そのバージョンが拠っているバージョン(そのバージョンが置き換えたバージョン、そのバージョンがさらに置き換えたバージョン、と続く)を通して、そのバージョンを正式に
  させないこともある。このときは、hold が正式にさせないそのようなバージョンごとに、そのバージョンを示し、その下に
  そのバージョンの部分への hold を示す。hold がなくても正式でないバージョンには、こうして示すものはない。

  ```text
    to replace sha256:…: that version is not formal, kept out by:
      phases: on hold by ? erin in inka review: wait for the board
      through sha256:…, a version it rests on:
        current: on hold by ? erin in inka review: not before the review
  ```

- `--tag` はこの報告を絞り込まない。報告はポリシーについてのもので、ノードについてのものではない。
- 部分は `inka review --policy` で受け入れる(「[ポリシーのレビュー](#ポリシーのレビュー)」)。
- `inka review --list` は、一覧のいちばん最後に同じ行を示す。ポリシーが正式なら何も示さない。
  対話的なレビューは、終了時に、ほかのすべてのあとで同じ行を示す。その場合も、ファイルにあるバージョンの
  もとで記録する。
- hold が書かれたときに正式だったバージョンの部分への hold は、そのバージョンを正式なままにする。このとき `inka eval` は、
  件数のあとにそのことを示し、それを理由に失敗はしない。

  ```text
  the policy stays formal, with parts on hold:
    role:lead: on hold by ? erin in inka review: not yet
  ```

  `inka eval --json` は、これらの hold を `policy_holds` として出力する。各要素は下の `holds` と同じ形である。
  1 つもなければこのキーを出力しない。
- `inka eval --json` は、これを `policy_not_formal` として出力する。バージョンが正式なときと、ポリシーのない
  プロジェクトでは、このキーを出力しない。

| キー | 値 |
| --- | --- |
| `version` | ファイルにあるバージョンのハッシュ。`kept_out_through` の中では、hold が正式にさせないバージョンのハッシュ |
| `replacing` | 受け入れが置き換えるバージョンとして示すバージョンごとに `{"replaces", "formal", "kept_out_by", "kept_out_through", "missing"}` |
| `replaces` | `replacing` の要素の中で、そのバージョンのハッシュ。バージョンなしなら `null` |
| `formal` | `replacing` の要素の中で、そのバージョンが正式かどうか。バージョンなしなら `true` |
| `kept_out_by` | `replacing` の要素の中で、そのバージョン自身の部分に適用中で、そのバージョンを正式にさせない hold |
| `kept_out_through` | `replacing` の要素の中で、そのバージョンが拠っているバージョンのうち hold が正式にさせないバージョンごとに `{"version", "holds"}` |
| `missing` | `replacing` の要素の中で、受け入れが足りない部分ごとに `{"part", "rules"}`。`formal` でなければ空 |
| `part` | レコードが示す形の部分。`role:<name>`、`phases`、`current`、`list`、`rule:<heading>` |
| `rules` | 満たしていない規則の見出し。誰か 1 人の受け入れが足りないだけなら空 |
| `eval_clean` | `missing` の要素の中で、満たしていない規則が `eval-clean` を求めていて、その規則が数える受け入れが記録されていなければ `true`。それ以外では省く |
| `holds` | 部分に適用中の hold ごとに `{"id", "part", "by", "comment"}`。`kept_out_by` の hold も同じ形 |

- LSP サーバは、論証の各ファイルの 1 行目に、ブロックの判定の上に、1 つのレンズで示す。
  `✗ the policy is not accepted: acceptances are missing of role:chief, current` であり、部分に hold が
  あれば、そのあとに `; on hold: list` を付ける。バージョンを示す受け入れがまだないあいだは、代わりに
  `: no acceptance of a part names a version to replace yet` を示し、示されたバージョンが正式でなければ
  `; a version named as replaced is not formal` を付ける。そのあとに、`, kept out by holds on current` の形で、
  そのようなバージョンを正式にさせない hold のある部分を続ける。そのバージョン自身の部分でも、そのバージョンが拠っているバージョンの部分でも、
  各部分を 1 度ずつ示す。

## ポリシーのレビュー

`inka review --policy` は、ノードの代わりに、ファイルにあるポリシーの部分をレビューする(`policy-language.md`、
ポリシーのレビュー)。ノードのレビューと同じ 3 つの形がある。一覧、コマンドラインでの 1 つの判断、端末での
セッションである。表示する内容は、core が、論証、レコード、置き換えるバージョンとして述べられたバージョンから
計算する。レコードはすべて core を通して作る。Web UI は同じ内容をポリシーのページに表示し、同じ関数で記録する
(`web-ui.md` の「ポリシーのページ」)。記録する `inka serve` は、署名なしで記録するセッションのこのレコードを、
保存するバージョンとともに書く。署名するセッションのものには、署名もせず、書きもしない。

| 形 | 引数 |
| --- | --- |
| 変わった部分の一覧 | `--policy --list [--verbose] [--online] [--replaces <version>]` |
| 部分への Accept | `--policy <part> --accept [--comment <text>] [--replaces <version>]` |
| 部分への Place hold | `--policy <part> --hold --comment <text> [--replaces <version>]` |
| 部分への Abstain | `--policy <part> --abstain [--comment <text>] [--replaces <version>]` |
| hold への Abstain | `--policy --abstain --on <hold> [--comment <text>] [--replaces <version>]` |
| Release hold | `--policy --release <hold> --comment <text> [--replaces <version>]` |
| セッション | `--policy [--all] [--online] [--replaces <version>]` |

- 部分は、レコードが示す名前で指定する。`role:<name>`、`phases`、`current`、`list`、または
  `rule:<heading>` である。見出しは正規形の文面で書く。たとえば `"rule:accept * #power"` である。
  ポリシーにない部分は拒否する。`` error: the policy has no part `role:nobody` `` と示す。
- `--policy` は、ノードについてのフラグとは組み合わせられない。`--tag`、`--state`、`--namespace`、`--order`、
  `--sign-holds`、`--resolved`、`--dismiss`、`--reattach` と `--to` である。`--replaces` と `--online` は `--policy` と
  だけ組み合わせる。`--online` は、部分を表示する形、つまり一覧とセッションにだけ付けられ、コマンドラインでの
  判断には付けられない。どれも使い方の誤りであり、終了コード 2 で終了する。
- `--as` は、ノードのレビューと同じように受け取る。一覧とセッションは、これでレビューする人自身の判断を読む。
- ポリシーを指定していないプロジェクトでは、どの形も 1 で
  失敗する。`error: the project has no policy: there is no part of a policy to record on` と示す。
- 部分への hold は、ノードへの hold と同じように指定する(hold の指定)。識別子か、その先頭の 8 桁以上で
  指定し、部分に記録された hold の中から探す。

### 置き換えるバージョン

部分へのレコードはすべて、ファイルにあるポリシーが置き換えるバージョンを示す。それを述べるのは、記録する人である
(`policy-language.md`、ポリシーのレビュー)。3 つの形は同じ方法でこれを決める。そのために git の履歴は
読まない。

- `--replaces <version>` で述べる。最初のバージョンとやり直しには `none` を、それ以外にはバージョンのハッシュの
  全体か、その先頭の 8 桁以上を指定する。先頭の桁は、保存されたバージョンのうち 1 つだけのハッシュの先頭で
  あるときに使える。そう読めないものは拒否する。
  `` error: `latest` does not name a version: --replaces takes `none`, the hash of a version, `sha256:` and 64 hex
  digits, or the first 8 or more of the digits `` と示す。
- `--replaces` がなければ、レコードから 1 つに決まるバージョンを使う。ファイルにあるポリシーの部分への受け入れが
  すでに示しているバージョンが 1 つだけなら、そのバージョンである。示されたバージョンがなければ、置き換えられて
  いない正式なバージョンが 1 つだけのときに、そのバージョンである。正式なバージョンが 1 つもなければ、
  バージョンなしである。受け入れが示すバージョンのうち数えるのは、置き換えられていない正式なバージョンだけである。
  以前の変更で入った部分への受け入れは、その変更が置き換えたバージョンを示しているからである。
- やり直し(正式なバージョンがあるのに、何も置き換えないこと)は、受け入れがすでにそれを示していても、
  提案しない。`--replaces none` で述べる。
- レコードから 1 つに決まらないとき(同じバージョンを置き換えた 2 つのブランチをマージしたあとなど)、一覧と
  コマンドラインでの判断は 1 で失敗し、選択肢を並べる。何も書かない。
  `error: the records do not say which version the policy in the file replaces; state it with one of: --replaces
  sha256:…, --replaces sha256:…, --replaces none (a restart)` と示す。セッションは、代わりに尋ねる。
- 述べられたバージョンが正式であることは core が確かめ、正式でなければ拒否する。
  `error: the policy in the file cannot replace sha256:…: it is not a formal version of the policy` と示す。
  そのバージョンを述べるべきだったかどうかは、履歴との照合が確かめる
  (「[レコードと履歴の照合](#レコードと履歴の照合)」)。
- ファイルにあるバージョンが正式になったあとは、何も置き換えない。その部分へのレコードは、そのバージョン自身を示す。
  このとき `--replaces` は読まず、そのことを 1 行で示す。
  `--replaces is not read: the version in the file is formal, and a record on a part of it names that version
  itself` である。

### 一覧

`inka review --policy --list` は、何を置き換えるか、それに対して変わった部分、部分に適用中の hold を出力する。
何も書かない。

```text
the policy in the file, version sha256:…, replaces version sha256:…
parts that changed: 3

── [1/3] rule:accept * #power ── changed ── acceptances missing ────────────────
   rule:accept * #power: the acceptances do not meet the rule `accept policy` of that version
   your last judgement on it: abstain

  accept * #power {
-     require: role(lead, 1)
+     require: role(chief, 1) or role(lead, 1)
  }

selects 1 node; the requirement of 1 changes

── [2/3] rule:accept objective * ── added ── acceptances missing ───────────────
   rule:accept objective *: the acceptances do not meet the rule `accept policy` of that version

+ accept objective * {
+     require: any(2)
+ }

selects 1 node; the requirement of 1 changes

── [3/3] list ── changed ── no acceptance missing ──────────────────────────────

  role chief
  role lead
  accept * #power
+ accept objective *
  accept policy

holds in force on parts: 1
  list: on hold by ? erin in inka review: a rule is missing
    hold sha256:…
```

- 最初の行は `the policy in the file, version sha256:…, replaces version sha256:…` である。最初のバージョンでは
  `… replaces no version: a first version`、正式なバージョンがあるときは `… replaces no version: a restart` と
  なる。ファイルにあるバージョンが正式なら、`the policy is accepted: version sha256:… is formal` となり、
  部分は並べず、適用中の hold が続く。
- 並べるのは変わった部分だけである。ファイルにあるポリシーの部分のうち、置き換えるバージョンが同じハッシュで
  持たないものを、正規形の順に並べる。何も置き換えないときは、すべての部分を並べる。置き換えるバージョンに
  その名前の部分がなければ `added`、あれば `changed` とする。削除された規則は、ファイルに部分を持たない。
  その削除は `list` を変える。
- 部分のヘッダは `acceptances missing` か `no acceptance missing` を示す。足りないものは、その下に `inka eval` と
  同じ言葉で示す。置き換えるバージョンの `accept policy` 規則のうち受け入れが満たしていないもの、または
  `no acceptance` である。そのうちの 1 つが `current` に `eval-clean` を求めていて、その規則が数える受け入れが
  まだ記録されていないときは、行が続く。`` …; `eval-clean` is not met: no acceptance of it is recorded yet,
  and one is recorded only while the evaluation passes `` である。`your last judgement on it:` は、いまの文面の部分への、置き換えるバージョンを示す
  レビューする人自身の最後の accept、hold、abstain を、あるときに示す。
- 続いて、正規形の差分を行ごとに示す。なくなった行には `-`、新しい行には `+` を付け、残った行には何も
  付けない。追加された部分は、すべての行が `+` である。
- 規則については、その規則が選ぶノードの数と、要件が変わるノードの数を 1 行で示す(`policy-language.md`、
  規則が何を変えるか)。`selects 3 nodes; the requirement of 1 changes` である。ポリシーの部分についての規則は
  ノードを選ばないので、代わりに、その規則が自分のバージョンの中で選ぶ部分を示す。
  `selects these parts of its own version: role:chief, list` である。
- ほかの部分とともに示す規則は、名前を付けて示す。削除された規則は `list` とともに示す。
  `` removed rule `accept fiat *`: selects 1 node; the requirement of 1 changes `` である。文面が同じで、
  `when` が片方の `current` でだけ成り立つためにノードに求めるものが変わる規則は、`current` とともに示す。
  `current` が変わっていなければ `phases` とともに示す。
  `` rule `accept fiat * when phase >= pdr`, whose text is the same: selects 1 node; the requirement of 1
  changes `` である。
- `--verbose` を付けると、要件が変わるノードを規則のあとに 1 つずつ示す。ノードの id、モード、description の
  冒頭を示し、続いて、前に求められていたものと、あとで求められるものを示す。同じラベルの規則を 1 行に 1 つ、
  見出し、`require`、フィルタとともに並べる。規則がなければ `the built-in requirement` とする。フィルタ
  `fresh` を持つ規則の行は、どのフェーズのレコードを残すかで終える。そのバージョンの `current` である。
  `` after: `accept cell`: any(1); only: fresh (fresh: of phase cdr) `` となる。

  ```text
  selects 1 node; the requirement of 1 changes
    leaf (fiat): the leaf is given
      before: the built-in requirement
      after: `accept * #power`: role(lead, 1); only: signed
  ```

- 最後に、ファイルにあるバージョンの部分に適用中の hold を、`inka eval` と同じ言葉で示し、その下に識別子を
  示す。hold がなければ何も示さない。

### それぞれのアカウントが誰か

ロールには、差分の下にもう 1 つのまとまりを表示する。`id(<provider>:<number>)` で書かれたメンバーごとに、
その上の正規形の文面と同じ順に 1 行で、そのアカウントが誰かを示す(`policy-language.md`、名前とアカウント)。
一覧は `--verbose` の有無にかかわらず表示し、セッションはその部分について尋ねる前に表示する。コマンドライン
での判断は部分を表示しないので、この行も表示しない。

```text
── [1/1] role:lead ── changed ── acceptances missing ───────────────────────────
   role:lead: no acceptance

- role lead { alice, bob, gina }
+ role lead {
+     // erin
+     id(github:42),
+     // alice
+     id(github:583231),
+     // gina
+     id(github:9)
+ }

id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`
id(github:583231): `alice`, from a signed record
id(github:9): nothing is known of this account: no record is signed by it; `--online` asks GitHub
```

- アカウントの名前は、証明書がその提供元と番号を示す、署名されたレコードのレビューする人の名前である。ノードへの
  レコードでも、ポリシーの部分へのレコードでもよい。名前を変えたアカウントには名前が複数あり、すべて表示する。
  `` id(github:1): `alice` and `alice2`, from signed records `` となる。
- コメントが示す名前は、メンバーに付いたコメントの最後の行である。`inka policy accounts` が、変換した名前を
  書く場所である。名前は、数えるときにレビューする人の名前を比べるのと同じ方法で比べる。
- コメントが名前を示していれば、見つかった名前と照らし合わせる。どの名前とも違うとき、行はアカウントのあとに
  `MISMATCH:` と書き、続けて、コメントが示す名前と見つかった名前を示す。この語は色の有無にかかわらず出力する
  ので、`grep MISMATCH` でそのようなメンバーをすべて探せる。コメントのないメンバーには食い違うものがないので、
  そのまま表示する。
- `--online` がなければレコードだけを読み、ネットワークは使わない。どのレコードにも署名していないアカウントは
  `nothing is known of this account: no record is signed by it` とし、GitHub のアカウントなら
  `` ; `--online` asks GitHub `` を、ほかのアカウントなら `, and its provider is not asked` を続ける。
- `--online` を付けると、表示する GitHub のアカウントを、それぞれ 1 回ずつ GitHub に尋ねる。
  `GET https://api.github.com/user/<number>` をトークンなしで送る。リクエストに含まれるのは番号だけで、尋ねる側の
  情報は含まれない。Google のアカウントは尋ねない。GitHub が答えた名前は、コメントが示してよい名前の 1 つに
  加わる:

  ```text
  id(github:42): MISMATCH: the comment says `erin`, the signed records name `bob`, and GitHub names `bob`
  id(github:583231): `alice`, from a signed record; `alice`, from GitHub
  id(github:7): `gina`, from GitHub
  id(github:8): `dave`, from a signed record; GitHub knows no such account
  id(github:9): nothing is known of this account: no record is signed by it, and GitHub knows no such account
  ```

  署名されたレコードのないアカウントの食い違いは
  `` MISMATCH: the comment says `erin`, GitHub names `bob` `` となる。
- GitHub には、何かを表示したり記録したりする前に尋ねる。一覧は出力の前に尋ねる。セッションは、置き換える
  バージョンが決まったあと、最初の部分の前に、1 回だけ尋ねる。GitHub から読める答えが得られないとき、つまり
  到達できないときや、リクエストの回数を制限しているときのように 200 と 404 以外のステータスを返したときは、
  何も記録せずに終了コード 1 で終了する。
  `` error: GitHub cannot be asked who `id(github:42)` is: it answered with the status 403; nothing is
  recorded `` と示す。
- これらの行は知らせるだけで、何も決めない。食い違いがあっても終了コードは変わらず、その部分は同じ判断を
  受け付ける。

### 部分への 1 つの判断

部分に判断のフラグを付けると、その判断を 1 つ記録して終了する。`frontend` は `review-args` である。

- レコードについて 1 行を出力し、そのレコードが示すバージョンを示す。
  `recorded accept of role:lead, replacing version sha256:… in records/carol.jsonl`、または
  `…, replacing no version in …` である。正式なバージョンの部分へのレコードでは
  `recorded hold of list, on version sha256:… of the policy, which is formal in records/erin.jsonl` となる。
- hold についてのレコードは hold を示し、括弧の中にその hold がある部分を示す。
  `recorded release of sha256:… (on role:lead), replacing version sha256:… in records/carol.jsonl` である。
- 規則は、すべてのレコードに共通のものである(`spec.md` の「記録」)。`--comment` のない `--hold` と `--release` は
  拒否する。いまの文面の同じ部分への、そのレビューする人の 2 つめ以降のレコードも、コメントがなければ拒否する。
  受け入れは、数えられるかどうかにかかわらず記録する。どの受け入れがバージョンを正式にするかは、評価が読む。
- `current` の受け入れは、置き換えるバージョンの規則がそれに `eval-clean` を求めているとき、評価が不合格の
  あいだは拒否する(`policy-language.md` の `eval-clean`)。今の論証を、置き換えるバージョンのもとで評価する。
  何も書かず、コマンドは 1 で終了する。拒否は、そのバージョンを挙げ、何が確立していないかを、`inka eval` の
  行を 1 行につないで示す。
  `` error: the acceptance of `current` is not recorded: a rule of the version sha256:…, which it replaces,
  asks for a clean evaluation (`eval-clean`), and the evaluation under that version does not pass: established
  1/2; blame: fiat:cell: no acceptance covers the current content `` である。そのバージョンのもとで
  `inka eval` が合格するようになれば、同じコマンドが受け入れを記録する。`current` への hold と abstain は、
  どちらの場合も記録する。
- 正式なバージョンの部分にも hold を置ける。そのバージョンは正式なままである
  (「[受け入れられていないポリシー](#受け入れられていないポリシー)」)。
- レコードは、証明書が有効なら端末の鍵で署名し、そうでなければ署名なしで書く。ノードへのレコードと同じ
  である(「[署名](#署名)」)。コマンドラインは、ほかの場所に置いた鍵のための下書きを作らない。鍵が端末に
  ない証明書や、鍵を読めない証明書では署名できず、そのことを警告して、部分へのレコードを `--as` のもとで
  署名なしで書く。これもノードへのレコードと同じである。署名の代わりに `-` を置いた下書きを作るのは、
  有効な証明書のある端末の `inka serve` のページのためだけであり、そこでは書く前に端末の鍵が署名する
  (`web-ui.md` の「ポリシーのページ」)。

### セッション

判断のフラグを付けない `inka review --policy --as <reviewer>` は、端末で部分を 1 つずつ辿る。ここで作った
レコードの `frontend` は `review` である。標準入力が端末でなければ、1 で拒否する。
`` error: standard input is not a terminal; use --policy --list to see the parts that changed, or the flag of a
decision to record one, such as `--policy <part> --accept` or `--policy <part> --hold --comment "..."` `` と示す。
このセッションは defeater を登録せず、hold が届いていない場所を覆うこともしない。書くのは、レビューする人が決めたものだけである。

- 何かを書く前に、セッションは置き換えるバージョンを示して尋ねる。`--replaces` が述べたバージョンか、レコードから
  1 つに決まるバージョンである。

  ```text
  this change replaces version sha256:…
  [y]es  [c]hange  [q]uit >
  ```

  最初のバージョンでは `this change replaces no version: a first version`、やり直しでは
  `this change replaces no version: a restart` となる。
- `[c]hange` は選択肢を並べる。置き換えられていない正式なバージョンをそれぞれ並べ、最後にバージョンなしを並べる。
  答えはその番号か `q` である。レコードから 1 つに決まらないときは、
  `the records do not say which version this change replaces` と示し、すぐにこの一覧を表示する。

  ```text
  the version this change replaces:
    1. version sha256:…
    2. version sha256:…
    3. no version: a restart
  number, or [q]uit >
  ```

- 続いて、変わった部分のうちレビューする人がまだ判断していないものを、一覧と同じように 1 つずつ表示する。
  それぞれ `[a]ccept`、`place [h]old`、`a[b]stain`、`[s]kip`、`[q]uit` を受け取る。ノードの要件を変える規則が
  ある部分は `[o]pen effect` も受け取る。これは `--verbose` と同じようにそのノードを出力し、もう一度尋ねる。
- レビューする人が判断済みのために表示しない部分があるときは、その数を 1 行で示す。
  `parts that changed: 3; 1 you have judged, not asked about (--all asks about them)` である。`--all` を付けると、
  変わった部分をすべて表示する。
- hold はコメントを尋ねる。コメントは必須である。いまの文面の同じ部分への、そのレビューする人の 2 つめ以降の
  レコードは、理由を示さなければならない。規則の文を出力してコメントを尋ね、そのコメントを付けて記録する。
  コメントがなければ、その部分を飛ばす。
- レコードを 1 つ記録するたびにプロジェクトを読み直し、次の部分をそのときの内容で表示する。プロジェクトが
  変わったために拒否されたレコードは作らず、その部分をいまの内容でもう一度表示する。ファイルにあるポリシーが
  セッションの開始時のバージョンでなくなったら、セッションを終え、コマンドは 1 で終了する。
  `` error: the policy in the file was version sha256:… when the session started and is version sha256:… now:
  the session ends here; start `inka review --policy` again to review it as it is now `` と示す。
- セッションの途中でファイルにあるバージョンが正式になったら、残りの部分は尋ねない。正式なバージョンの部分への
  レコードは、何を置き換えるかをもう示さないからである。その数を 1 行で示す。
  `the version in the file is formal now: 2 parts are not asked about` である。
- 部分のあと、部分に適用中の hold を 1 つずつ、罫線の行 `── hold on role:lead ──` の下に表示する。誰が置いたか、
  理由、識別子を示す。それぞれ `re[l]ease hold`、`a[b]stain`、`[s]kip`、`[q]uit` を受け取る。release は
  コメントを尋ねる。このセッションでレビューする人が置いた hold と、レビューする人が abstain した hold は尋ねず、
  その数を 1 行で示す。
  `holds in force on parts: 2; 1 you placed in this session or have abstained on, not asked about` である。
- セッションの開始時にファイルにあるバージョンが正式なら、
  `the policy is accepted: version sha256:… is formal` と `no part of the policy has changed` を示し、hold だけを
  辿る。
- セッションは `decisions recorded: N` で終わる。続いて
  `the policy is accepted: version sha256:… is formal` を示す。バージョンが正式でないあいだは、`inka eval` が
  それについて示す行を示す(「[受け入れられていないポリシー](#受け入れられていないポリシー)」)。
  判断をしたのに記録できなかったものがあれば 1 で終了し、それ以外は 0 で終了する。レビューする人が途中で
  やめたときも 0 である。

## 名前をアカウントに変換する

`inka policy accounts [<role>...] [--path <dir>] [--online]` は、プロジェクトのポリシーのロールの中の名前を
`id(<provider>:<number>)` に書き換える(`policy-language.md`、名前とアカウント)。ロールを指定するとそのロールを、
指定しなければすべてのロールを変換する。変換は core の 1 つの関数である。プロジェクトに対する変換の全体、
つまりレコードを読み、GitHub に尋ね、変換し、ファイルを書くことも 1 つの関数であり、コマンドと、記録する
`inka serve` のポリシーのページの両方がそれを実行する(`web-ui.md` の「ポリシーのページ」)。そのため、
どちらも同じファイルを書く。

- 名前の番号は、プロジェクトのレコードストアにある、その名前で署名されたレコードの証明書の番号である。ノードへの
  レコードでも、ポリシーの部分へのレコードでもよい。`--online` がなければほかには何も読まず、ネットワークも使わない。
- `--online` を付けると、変換するロールの中の GitHub の名前を、それぞれ GitHub に尋ねる。
  `GET https://api.github.com/users/<login>` をトークンなしで送る。リクエストに含まれるのは名前だけで、尋ねる側の
  情報は含まれない。署名されたレコードのない名前は、その答えから変換する。署名されたレコードのある名前は、
  GitHub が同じアカウントを答えるか、そのログイン名をもう知らないときにだけ変換する。Google の名前、つまり `@` を
  含む名前は尋ねない。Google はメールアドレスからアカウントの番号を返さないからである。
- 変換したメンバーには、元の名前をそのすぐ上のコメントとして残す。すでにコメントがあれば、そのあとに続ける。すでに
  `id(...)` で書かれたメンバーと規則は変えない。ファイルは `inka fmt` と同じレイアウトで書くので、変換した
  メンバーのあるロールは 1 行に 1 メンバーになる。
- 名前で書かれたメンバーごとに、どうなったかを標準出力に 1 行で示す:

  ```text
  role `lead`: `alice` becomes `id(github:583231)`, from a signed record
  role `lead`: `bob` becomes `id(github:42)`, from GitHub
  role `lead`: `carol` is left: no record is signed under it; `--online` asks GitHub
  role `lead`: `dana@example.com` is left: no record is signed under it, and Google gives no number for an address
  role `lead`: `erin` is left: no record is signed under it, and GitHub knows no such login
  role `lead`: `frank` is left: the numbers disagree: the signed records name `id(github:7)`, and GitHub names `id(github:9)`
  ```

- 変換しなかった名前があっても、ほかの名前は変換する。名前の番号が食い違うとき、つまり署名されたレコードと GitHub が
  別のアカウントを指すときや、レコードだけで 2 つのアカウントがあるときは、その名前は別のアカウントに移っている。
  その名前はそのままにして番号をすべて示し、標準エラーの `error:` の行でその名前を挙げ、ほかの名前を書いたあと
  1 で終了する。レコードがないために残した名前だけなら、コマンドは失敗しない。
- ポリシーファイルは、プロジェクトのほかのファイルと同じように書く(`spec.md` の「作業ツリーへの書き込み」)。
  プロジェクトのロックを取り、コマンドが読んだすべてのファイル(`inka.toml`、ポリシーファイル、論証、
  レコード)が読んだ内容のままであるときにだけ書く。GitHub の応答を待つあいだなどに変わったプロジェクトは
  そのままにし、コマンドは 1 で終了する:
  `` error: … changed after it was read; nothing was written ``。
- ポリシーファイルは、そのパスがプロジェクトの中で指す場所に書く。リンクを通しては書かず、`.git`
  ディレクトリの中にも書かない。これは GitHub に尋ねる前と、ファイルを書く直前の 2 回確かめる。リンクである
  ポリシーファイルは拒否し、何も書かない:
  `` error: … is a link; a conversion writes no file through one ``。
- 書くのはポリシーファイルだけで、レコードは書かない。変換したロールはハッシュの変わった部分なので、ファイルにある
  バージョンは、そのロールをもう一度受け入れるまで正式でない(「[ポリシーのレビュー](#ポリシーのレビュー)」)。
  最後の行がそれを示す:

  ```text
  wrote `project.inkapolicy`: 2 converted, 4 left
  the version in the file is not formal until `role:lead` is accepted again: run `inka review --policy`
  ```

  変換した名前が 1 つもなければ、ファイルを書かない:
  `` nothing was converted: `project.inkapolicy` is not written ``。
- 次のときは何も書かず、1 で終了する。指定したロールが宣言されていないとき
  (`` error: the policy declares no role `crew` ``)、プロジェクトが check を通らないかポリシーを持たないとき、
  `--online` で GitHub から読める答えが得られないときである。最後のものは、GitHub に届かないときと、リクエストの
  頻度を制限されたときのように 200 と 404 以外のステータスが返ったときである。

## レコードと履歴の照合

`inka eval` は、プロジェクトのレコードを、読む前に git の履歴と照合する。HEAD の各親コミットが
`records/` の下に持っているものは HEAD に、HEAD が持っているものは作業ツリーに、残っていなければ
ならない(`spec.md` の「評価の意味論」)。この検査をするコマンドはほかにない。

- 欠けているものは、それぞれ `error:` の 1 行として標準エラーに出力する。順序はファイルの順、行の順である。
  標準出力には何も出力せず、コマンドは 1 で終了する。
  - HEAD にあって作業ツリーにない行(どのコミットが追加した行でも同じである):
    `error: records/alice.jsonl: line 2 of HEAD is missing from the working tree`。番号は、HEAD の
    ファイルでの行番号である。
  - HEAD の親コミットにあって HEAD にない行:
    `error: records/alice.jsonl: line 2 of parent commit 1a2b3c4 is missing from HEAD`。作業ツリーにも
    なければ `and from the working tree` が続く。番号は、親コミットのファイルでの行番号である。その
    ファイルに同じ行が複数あるときは、作業ツリーについては、どの行かを特定せず、同じ行が 1 つ足りない
    ことだけを述べる。`…is missing from HEAD, and the working tree lacks a copy of the same line` である。
  - 保存されたビュー: `error: records/views/<hash>.json: the stored view of HEAD is removed or changed in
    the working tree`、または `the stored view of parent commit 1a2b3c4 is removed or changed in HEAD`。
    後者には `and in the working tree` が続くことがある。
  - パスは、プロジェクトを指定したパスに `records/` 以下を続けたものである。行の文面は出力しない。
- HEAD では LF なのに作業ツリーでは CRLF になっているファイルは、1 件のエラーにする。CRLF を LF と
  みなしても欠けている行だけを、行として列挙する。
  `error: records/alice.jsonl: the working tree has CRLF line endings where HEAD has LF: git's line-ending
  conversion wrote the file so, and a record is compared byte for byte` である。LF が続かない CR は行末では
  ない。最後の行がそのような CR で終わっていれば、欠けた行として扱う。エラーのあとに、`help:` として、
  安全なことだけを 1 度出力する。ステージ、コミット、削除、checkout をするコマンドは示さない。
  - すべてのエラーが改行のものであるとき: 欠けているものはないこと、`inka fmt <パス>` を実行すれば
    レコードのファイルがその場で LF の改行に戻ること(パスは `inka eval` に指定したもので、シェルが
    分割するものは引用符で囲む)、それまではレコードをステージもコミットもせず、`records/` を削除しない
    こと、そして git が再び変換しないように、プロジェクトのディレクトリの `.gitattributes` に 3 行
    `records/*.jsonl -text`、`records/views/** -text`、`records/policies/** -text` を加えることを示す。
    レコード、保存されたビュー、保存されたポリシーのバージョンのための行である。`inka eval my-argument` なら、
    コマンドを示す文は ``Run `inka fmt my-argument` to give the record files LF line endings again, in
    place.`` となる。シェルが変えてしまうパスは引用符で囲み(Unix ではバックスラッシュも)、`-` で始まる
    パスはオプションと取られないように `--` のあとに置く。UTF-8 でないパスはそのままでは出力できない
    ので、そのときのコマンドは ``In the project directory, run `inka fmt .` `` となる。
  - ほかのもの(欠けた行、変更されたビュー)も報告されているとき: それを先に元に戻すこと、
    `inka eval` が改行だけを報告するようになるまでレコードをステージもコミットもしないことだけを示す。
    コマンドは示さない。`inka fmt` では欠けたものは戻らず、そこでステージすると、欠落がコミットされ、
    1 段の検査では見えなくなるからである。
  - git のコマンドを示さない理由: 変換が無効のときの `git add` は CRLF の行をそのまま保存し、コミット済みの
    すべての行を書き換えてしまう。また、checkout し直すために `records/` を削除すると、git が追跡して
    いない、あるいは無視しているレコードのファイルが失われる。inka はそれらも読む。`inka fmt` が git を
    実行するのは HEAD を読むためだけで、ステージもコミットもしない。git が追跡していないファイルや無視
    しているファイルも含めて、その場で書き換える。書き込みは、論証ファイルと同じく、プロジェクトの
    ロックのもとでの条件付きの書き込みである。HEAD が CRLF で持っているファイルはそのままにする
    (`formatting.md` の「コマンド」)。
- 作業ツリーのレコードのパスにあるものが通常のファイルでないとき(パイプ、デバイス)は、開かず、
  なくなったものとして扱う。
- 検査が見る場所にシンボリックリンクを持っているコミットは、パスとコミットを示すエラーにする。
  `error: records/alice.jsonl: a symbolic link in HEAD: a record file committed as a symbolic link cannot be
  checked against the history; commit the file itself` である。親コミットのときは
  `in parent commit 1a2b3c4` になり、`records/` や `records/views/` そのものがリンクのときは
  `a directory of records committed as a symbolic link cannot be checked against the history; commit the
  directory itself` になる。作業ツリーでだけリンクになっているものはエラーではなく、リンクの先の内容で
  比べる。
- 履歴は、プロジェクトのディレクトリが属するリポジトリのものである。作業ツリーの `records/` が
  ディレクトリでも、別の場所へのリンクでも、なくなっていても変わらない。`GIT_DIR` やそれに類する変数が
  何を指していても変わらない。
- 欠けているものを元の位置に戻せば、評価は再開する。コミットで消したものは、もう一度コミットするまで
  HEAD にないままである。
- 履歴を読めないときは検査をしない。そのことを、理由とともに `warning:` の 1 行として標準エラーに出力し、
  評価を続ける。レポートと終了コードは、履歴との照合をしない評価のものである。このとき検査はどの部分も
  行わない。HEAD と作業ツリーの比較も行わない。
  - `warning: the records were not checked against the history: the project is not in a git repository`
  - `warning: the records were not checked against the history: the commit at HEAD cannot be read`
  - `warning: the records were not checked against the history: a parent commit of HEAD cannot be read`。
    HEAD で終わる浅い clone がこれにあたる
  - `warning: the records were not checked against the history: a path in the history cannot be named on
    this system`
  - ``warning: the records were not checked against the history: `git` cannot be run``。`git` がパスに
    ないときである
- レコードの行と保存されたビューは、`records/` だけを読んで比べる。HEAD とその親のマニフェストと、
  マニフェストが指すポリシーのファイルは、そのあとで履歴から別々に読む。このどちらかを読めなければ、
  ポリシーのバージョンのほかは検査する。欠けたり変更されたりしたレコードの行と保存されたビューは
  上のとおり報告し、`history_check` は `"made"` である。検査しなかったものは、理由とともに `warning:` の
  1 行で示す。このとき、保存されたポリシーのバージョンは比べない。
  - `warning: ./inka.toml: the manifests of HEAD and of its parents, or the policy files they name, could
    not be read from the history (a parent commit of HEAD cannot be read), so the versions of the policy of
    HEAD were not checked against the history`
- HEAD をその親に対して、ポリシーのバージョンについても検査する
  (`policy-language.md` の「ポリシーのレビュー」にある履歴との照合)。失敗するものは、上と同じように
  それぞれ `error:` の 1 行で示し、コマンドは 1 で終了する。その 1 つが、第 1 親で有効なバージョンから
  続いていないポリシーである。
  - `error: project.inkapolicy: the version of the policy in HEAD is not the one in force in the first parent
    commit of HEAD, nor based on it: the change must be accepted under the version in force`。`--since` では、
    コミットとその第 1 親を ID で示す。`the version of the policy in commit 3c4d5e6 is not the one in force in
    its first parent commit 1a2b3c4, nor based on it` である。親が 1 つのコミットでは
    `its parent commit 1a2b3c4` と示す。
  - その段を取り込む前、つまりマージやコミットをまだ作っていないうちに解消するには、ブランチの変更を、
    有効なバージョン、つまり第 1 親のバージョンの上でやり直し、そのバージョンを置き換えられるバージョン
    として示して受け入れを記録する(`inka review --policy`)。マージは、マージ先のブランチのポリシーを
    保つか、そのバージョンに基づくバージョンを持つ。
  - すでにコミットした段は、あとのコミットでは解消できない。`inka eval --since` は範囲のコミットを
    それぞれ自身の第 1 親に対して検査するので、あとのコミットで何を受け入れても、そのコミットで失敗し
    続ける。検査する履歴の中で、そのコミットを置き換える必要がある。段が有効なバージョンの上で作られる
    ようにブランチを作り直し、範囲をもう一度検査する。`--since` のない `inka eval` が親に対して検査する
    のは HEAD だけなので、あとのコミットが HEAD になれば、その段は報告しなくなる。
- もう 1 つが、HEAD が追加した部分 `current` の受け入れのうち、それが示すバージョンの規則が `eval-clean` を
  求めていて、HEAD がそのバージョンのもとで評価に合格しないものである(`policy-language.md` の
  `eval-clean`)。記録はそのような受け入れを拒否するので、これは、手で書かれたか、評価をしないツールが
  書いたものである。評価するのはコミットであり、作業ツリーではない。コミットの論証、values、証拠、
  レコードを評価する。
  - ``error: records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part `current` of the
    policy under a version whose rule asks for a clean evaluation (`eval-clean`), and the argument of HEAD does
    not pass the evaluation under that version (established 0/3): such an acceptance is recorded only while
    the evaluation passes``。`--since` では、コミットを ID で示す。`line 1, which commit 3c4d5e6 adds` と
    `the argument of commit 3c4d5e6` である。括弧の中は、そのコミットをそのバージョンのもとで評価したときに
    `inka eval` が出力する数である。全体の結果を不合格にしている hold があればその数が続き
    (`established 2/2; 1 hold fails the overall result`)、バージョンが正式でなければ
    `that version is not formal` が続く。評価できなかったときは、その理由である。
  - HEAD の親がすでに持っている受け入れを別の行にもう一度書いたものは、評価し直さない。コミットは、その
    マニフェストがどの `inka-version` を挙げていても、実行中の inka が評価する。
  - それを追加した段で失敗し、その後の段では失敗しない。その受け入れが HEAD の親に入ったあとは、評価は
    それを記録されたものとして数える。
  - コミットを評価できないときは、その受け入れをこれに照らして検査しない。そのことを、理由とともに 1 行で
    示す。`inka eval` では `warning:` であり、評価はそのまま続く。`--since` では `error:` である。
    ``warning: records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part `current` of the
    policy under a version whose rule asks for a clean evaluation (`eval-clean`), and HEAD cannot be evaluated
    (what it holds does not load as a project: cannot read test evidence file `evidence.json`: no such file),
    so the acceptance was not checked against the history``。理由は次のとおりである。履歴の読み取りが
    失敗した。マニフェストが、絶対パスか `..` を含むパスで values や証拠のファイルを挙げている。論証、
    values のファイル、証拠のファイルがあるはずの場所に、シンボリックリンクかサブモジュールがある。
    マニフェストが挙げる証拠のファイルをコミットが持たないときのように、ファイルをプロジェクトとして
    読み込めない。作業ツリーを、コミットの代わりに読むことはしない。
- もう 1 つが、ポリシーの部分への hold のうち、バージョンを示さないか、正式でないバージョンを示していて、
  正式なバージョンがその名前の部分を持つときに追加されたものである。`inka review --policy <part> --hold` は、
  正式なバージョンがその部分を持つところでは、バージョンを示す。例外は 1 つである。正式なバージョンがあるときの
  `--replaces none`、つまりやり直しのレビューでは、バージョンを示さない hold を記録する。その hold は、やり直しが
  それを行った段で失敗するのと同じく、それを追加した段で失敗する。それ以外のそのような hold は、手で書かれた
  ものである。
  - ``error: records/mallory.jsonl: line 1, which HEAD adds, is a hold on the part `role:lead` of the policy
    and names no formal version, while a formal version has that part: a hold on a part names the version it
    is placed under, and one that names none keeps every version that has the part from being formal``。
    `--since` では、コミットを ID で示す。`line 1, which commit 3c4d5e6 adds` である。
  - それを追加した段で失敗し、その後の段では失敗しない。HEAD の親がすでに持っているそのような hold は
    報告しない。評価は実行され、hold が release されるまで、ポリシーが受け入れられていないことを、その hold と
    ともに報告する。
- `inka eval --json` は、どちらだったかを `total` のあとの `history_check` に出力する。値は `"made"` か
  `"not made"` である。

### `--since` でコミットの範囲を検査する

上の検査が比べるのは 1 段だけである。HEAD の親より前のコミットで消された行は検出できない。
`inka eval --since <commit>` は、まず `<commit>` より後から HEAD までのコミットのそれぞれを、その親と
比べる。`<commit>` そのものは検査しない。そのあと、このフラグがないときと同じように評価する。CI では、
履歴をすべて取得した clone の上で、プルリクエストのコミットに対してこれを実行する。
`inka eval --since <プルリクエストのベースのコミット>` である。プルリクエストのマージ結果の上で実行すると、
範囲にはマージコミットが入り、その第 1 親はベースブランチである。このとき、プルリクエストの
ポリシーを、ベースブランチで有効なバージョンに照らして検査する。

- `<commit>` は git がコミットを指定する書き方で指定する。id、ブランチ、`HEAD~3` などである。HEAD の
  祖先でなければならない。
- 範囲のコミットのうち、親が持っているものを欠いているコミットをすべて、古い順に報告する。欠けている
  もの 1 つにつき `error:` の 1 行で、形は 1 段の検査と同じだが、HEAD の位置にそのコミットが入る。
  `error: records/alice.jsonl: line 2 of parent commit 1a2b3c4 is missing from commit 3c4d5e6` と
  `error: records/views/<hash>.json: the stored view of parent commit 1a2b3c4 is removed or changed in commit
  3c4d5e6` である。マージの親はすべて比べる。標準出力には何も出力せず、コマンドは 1 で終了する。
- 範囲を読めないこともエラーであり、1 で終了してレポートを出力しない。1 段の検査が警告にとどめるのとは
  異なる。
  - ``error: the records cannot be checked since `main`: it names no commit in the repository``
  - ``error: the records cannot be checked since `main`: it is not an ancestor of HEAD``
  - ``error: the records cannot be checked since `main`: commit 3c4d5e6 or a parent of it cannot be read``。
    範囲の手前まで届いていない浅い clone がこれにあたる。範囲のコミットは、レコードを変更していない
    ものも含めて、すべて親がリポジトリになければならない。リポジトリにないコミットが消したものは
    見えないからである
  - ``error: the records cannot be checked since `main`: the commit at HEAD cannot be read``
  - ``error: the records cannot be checked since `main`: the project is not in a git repository``
  - ``error: the records cannot be checked since `main`: `git` cannot be run``
- 範囲のコミットが、検査が見る場所にシンボリックリンクを持っているときも、同じようにコミットを示して
  報告する。`error: records/alice.jsonl: a symbolic link in commit 3c4d5e6: a record file committed as a
  symbolic link cannot be checked against the history; commit the file itself` である。
- 範囲は、1 段の検査と同じように読む。プロジェクトのディレクトリが属するリポジトリから読み、作業ツリーの
  `records/` が何になっていても、`GIT_DIR` やそれに類する変数が何を指していても変わらない。
- 範囲に問題がなければ、範囲については何も出力せず、評価が続く。HEAD と作業ツリーの検査もそこで行う。
  出力と終了コードは、フラグのない `inka eval` と同じである。
- `--since` は `--json` とも `--tag` とも併用できる。このとき `inka eval --json` は、`history_check` の
  あとに `history_range` を出力する。範囲の起点のコミットと終点のコミットの短い id である。
  `{"since": "1a2b3c4", "head": "9f8e7d6"}`。`--since` がなければ、このキーを出力しない。
- 範囲の検査が比べるのは、いまあるコミットである。rebase や force push で書き換えられたブランチには、
  それまであったコミットがもうないので、それらが持っていたものは何とも比べない。これはホスティング
  サービスのブランチ保護に任せる。

### 追加されたレコードをオンラインで確かめる

評価はオフラインで行い、レコードの timestamp は書いた人の自己申告なので、`inka eval` は証明書が今
有効かどうかを判断できない(`spec.md` の「本人確認」)。`inka eval --since <コミット> --online` は
それを問い合わせる。共有ブランチに取り込む前の検査である。`--online` は `--since` とだけ併用でき、
`--since` がなければ使い方の誤りとして終了コード 2 で終わる。

- 確かめるのは、作業ツリーのレコードの置き場が読み込むレコードのうち、`<コミット>` の置き場が
  読み込んだレコードの行になかった、署名のあるレコードである。範囲のコミットが追加したもの、置き場の
  外から移したり名前を変えて置き場に入れたファイルのもの、作業ツリーにだけあるもの、どれも含む。
  どちらの側も評価が読むものに限る。置き場の直下の `*.jsonl` のファイルで、同じレコードの行が
  いくつかあれば最初の行である。`<コミット>` で置き場にあっても読まれなかった行(別の種類の
  ファイルにある行や、同じレコードの前の行のあとにある行)は、今読まれるなら確かめる。レコードは
  置き場全体で比べるので、置き場の中で別のファイルに移っただけのレコードは確かめ直さない。署名の
  ないレコードは確かめない。署名のあるレコードが追加されていなければ、何も問い合わせず、
  ネットワークも使わない。ポリシーの部分への
  レコードも、ノードへのレコードと同じく確かめる。
- 発行者の公開の記録を `GET /log` でページごとに全部読み、最初の行から、発行者と同じ形でハッシュの
  鎖を確かめる(`issuer.md` の「公開ログ」)。そのうえで、レコードごとに次の 3 つを確かめる。
  1. レコードが持つ証明書が記録にあること。漏れた発行者の鍵で作った証明書はここで拒否される。
  2. その鍵が止められていないこと(「鍵を止める: `inka auth --stop`」)。
  3. 証明書が、コマンドを実行する端末の時計で今有効であること。その後に期限が切れた証明書で
     作ったレコードは、timestamp が有効期間の中にあって `inka eval` が受け入れるものでも、
     失敗する。
- この検査は、範囲の検査と HEAD の検査のあとに行い、それらと同じ形で報告する。失敗したレコード
  ごとに、ファイルと行とすべての理由を `error:` の 1 行で、ファイルと行の順に出力する。標準出力には
  何も出力せず、終了コードは 1 である。
  - `error: records/alice.jsonl:3: the certificate is not in the public log of the issuer`
  - `error: records/alice.jsonl:3: the key SHA256:nThbg6… was stopped on 2026-12-20`
  - `error: records/alice.jsonl:3: the certificate expired at 2026-12-08T00:00:00Z; the change adds a record
    under a certificate that has expired: rewrite the unmerged branch so that it no longer adds this record,
    then record the judgement again under a current certificate`
- 確かめられないときも失敗とし、`error:` の 1 行を出力して終了コード 1 で終わる。確かめていない
  ものを共有ブランチに入れないためである。ネットワークが応答しなかったときは、もう一度実行すれば
  よい。
  - ``error: the records added since `main` cannot be checked online: the public log of the issuer cannot
    be read: it could not be reached: …``
  - ``error: the records added since `main` cannot be checked online: the public log of the issuer is not
    one chain: row 7 does not follow the row before it``
  - ``error: the records added since `main` cannot be checked online: what the record store held at `main`
    cannot be read from the history: …``
- `<コミット>` が指すコミットは範囲の検査のときに一度だけ解決し、レコードの置き場はそのコミットと
  比べる。コマンドの実行中にブランチが動いても、何が追加されたかは変わらない。レコードも一度だけ
  読み、オンラインで確かめたものを評価する。その間にレコードのファイルが変わったとき(別の `inka`
  が追記したときなど)は評価を止める。もう一度実行すれば、そのときのものを確かめる。
  - `error: records/alice.jsonl changed while the records were checked online: what would be evaluated is
    not what was checked; run the check again`
- すべてのレコードが通れば、出力と終了コードは `inka eval --since <コミット>` と同じである。`--json` と
  `--tag` もそこでの扱いと同じである。
- 証明書の 30 日を過ぎても開いたままのプルリクエストは、検査をもう一度実行すると失敗する。レコードは
  追記するだけなので、判断を記録し直しても期限切れのレコードは範囲から消えない。まだマージしていない
  ブランチを、そのレコードを追加しないように書き直し、そのうえでその時点で端末が持つ証明書で判断を
  記録し直す。共有ブランチがすでに持っているものは書き直さない。

CI では、範囲を読めるように完全なクローンの上で、プルリクエストが追加したレコードに対して実行する。

```yaml
on: pull_request

jobs:
  records:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - run: cargo install --locked inka-cli
      - run: inka eval --since ${{ github.event.pull_request.base.sha }} --online
```

この検査を実行しないプロジェクトと、`inka eval` だけでは、そのようなレコードは止まらない。

## 鍵で署名されたレコード

鍵を停止しても、その鍵が署名したレコードは無効にならない。それらを一覧し、人が決める(`spec.md` の
「本人確認」)。`inka eval --signed-by <fingerprint>` は、評価の代わりにそれらを一覧し、0 で終了する。

```text
3 records signed by SHA256:nThbg6…
  2026-12-07T08:30:00Z  accept  fiat:drag_model_valid  1a2b3c4        records/iwata.jsonl:4
  2026-12-08T10:02:11Z  hold    bind:margin_ok         5d6e7f8        records/iwata.jsonl:7
  2026-12-12T09:15:40Z  accept  fiat:attitude_rule     not committed  records/iwata.jsonl:9
```

- `<fingerprint>` は鍵の SHA-256 の指紋である。レコードの `key_id` が持ち、`ssh-keygen -l` が出力する
  形で、`SHA256:` と base64 の 43 文字である。それ以外は使い方の誤りである。
- `key_id` がその指紋であるレコードをすべて一覧し、それ以外は一覧しない。レコードは `inka eval` と同じ
  ように読んで検証し、読めないストアはエラーで、1 で終了する。見出しでレコードの数を示す。1 件のときは
  `1 record signed by …` である。何も署名していない鍵では見出しだけになり、
  `0 records signed by SHA256:…` である。
- レコード 1 件につき 1 行で、タイムスタンプの順に並べ、列を揃える。列は、タイムスタンプ、ラベル、
  対象、その行を最初に追加したコミット、プロジェクトのディレクトリからのファイルと行である。
- コミットは、その行を追加したコミットの短い id である。HEAD のファイルについて `git blame` が示す
  ものである。HEAD にない行は `not committed` で、作業ツリーにだけある。
- プロジェクトは評価のときと同じように読み込み、読み込めないプロジェクトも同じように報告する。評価は
  せず、レコードと履歴の照合もしない。
- 履歴を読めないときは、コミットをすべて `unknown` とし、その理由を `warning:` の 1 行として標準エラーに
  出力する。レコードと履歴の照合と同じ書き方である。
  - `warning: the commits that added the records were not read from the history: the project is not in a git
    repository`
  - `warning: the commits that added the records were not read from the history: an earlier commit of the
    history cannot be read`。浅い clone がこれにあたる。そこでは端のコミットが、持っている行をすべて
    追加したように見える
  - ``warning: the commits that added the records were not read from the history: `git` cannot be run``
- `--json` は、同じレコードを同じ順に JSON の配列で出力する。1 件につき 1 つのオブジェクトである。

  | キー | 値 |
  | --- | --- |
  | `timestamp` | レコードのタイムスタンプ。保存されている形のまま |
  | `label` | レコードのラベル |
  | `target` | レコードが判断する対象。`<kind>:<id>` |
  | `commit` | その行を追加したコミットの短い id。コミットされていないときと分からないときは `null` |
  | `commit_status` | `"committed"`、`"not committed"`、または履歴を読めないときの `"unknown"` |
  | `file` | プロジェクトのディレクトリからのレコードのファイル |
  | `line` | ファイルでのレコードの行。1 から数える |

- `--signed-by` は `--json` と併用できる。`--since` や `--tag` との併用は使い方の誤りである。評価をしない
  ので、その前に検査する範囲がなく、レコードはノードが何を持っているかに関わらず一覧するからである。

## タグで絞り込む

`inka eval` と `inka review`(一覧と対話的なレビュー)の `--tag <tag>` は、一覧する対象と辿る対象を絞り込む。
それ以外は何も変えない。

- 残るのは、論証の現在の内容でそのタグを持つノードと、hold を記録したときにそのタグを持っていたノードへの
  hold である。hold のタグはレコードのタグである。どのノードに適用されるかは決めない。ノードがタグを
  失ったあとも、ノードがなくなったあとも、hold はそのタグで見つかる。
- `--tag` を複数指定すると、すべてを持つものだけが残る。タグは `#` を付けても付けなくてもよい。
- 全体の結果は絞り込まない。`inka eval` の数と終了コード、`inka review --list` の要約の行は、論証全体の
  ものである。絞り込んでいるあいだは、出力がその直後の 1 行でそのことを示す。
  `showing only what carries #mass: 2 of 6 nodes and 1 of 3 holds are listed; the count above and the exit
  code are of the whole argument` である。対話的なレビューは最初にそれを示し、レビューが残っている対象は
  論証全体のものであることを示す。
- 対話的なレビューの最後の行も、残っている対象を論証全体で数える。絞り込んでいるあいだは、そのうち
  タグを持つものの数を添える。`decisions recorded: 1; targets remaining: 2 (0 of them with #mass)` である。
- 対話的なレビューは、一覧が示すのと同じ hold について尋ねる。一覧に出る hold のうち、辿らないノードに
  だけ適用されているもの(hold を置いたあとでノードからタグが外された場合など)は、対象の前に、
  `Hold on a node that is not listed` の見出しで、その hold だけを表示する。誰がどこに置いたか、理由、
  適用されている場所、release が満たしていない `release` 規則、その hold を除外する `hold` 規則、
  置かれたときのテキストを示す。選べるのは `re[l]ease hold` と `a[b]stain` である。
  そのノードは絞り込みの一覧にないので、ノードへの判断は尋ねない。ここでは defeater への変換もしない。
  変換は、そのノードを辿るレビューで、ノードに対して行う。選んだ操作が、プロジェクトが変わったために
  記録されず、読み直したプロジェクトでその hold が全体の結果を不合格にしているときは、その場で、
  不合格にしている hold として尋ねる。選択肢には `r[e]attach hold` が加わる。
- 対象になるのは、表示する時点のプロジェクトでタグを持つノードである。セッションの途中でタグを失った
  対象は表示せず、そのことを示す。`fiat:twin no longer carries #mass: left out of this walk` である。
- `inka eval --json` では、配列 `nodes`、`blame`、`holds`、`left_out` を絞り込み、`established` と `total` は
  絞り込まない。`filter` がタグを持つ。`{"tags": ["mass"]}` である。タグの指定がなければ、このキーを出力しない。
- 示すポリシーが除外したレコードは、一覧に残ったノードのものと、一覧に残った hold の release である。
- `--tag` は一覧か対話的なレビューと組み合わせる。判断のフラグと組み合わせるのは、使い方の誤りである。

## 状態と名前空間で絞り込む、並び順を選ぶ

`inka review`(一覧と対話的なレビュー)は、レビューの状態と名前空間でも、一覧する対象と辿る対象を
絞り込める。並び順も選べる。それぞれの絞り込みと並び順は core(`queue::QueueChoice`)に 1 つだけ定義する。
Web UI も同じものを同じ結果で提供する(`web-ui.md` の「絞り込みと並び順」節)。

- `--state <state>` は、その状態の対象を残す。`not-accepted`、`changed`(承認後に変更された)、
  `accepted-by-others`、`on-hold`、`blocked` のいずれかである。複数指定すると「または」で結ぶ。
- `--namespace <namespace>` は、その名前空間とその下の名前空間の対象を残す。`power` は `power::eps` も
  含む。`::` はルートだけを表す。複数指定すると「または」で結ぶ。
- 種類の違う絞り込みは「かつ」で結ぶ。タグどうしは、前節のとおり「かつ」のままである。
- `--order <order>` は、`leaves-up`(既定。部分木ごとに葉から根へ)、`roots-down`(どのノードも、その下に
  あるすべてのノードより前)、`file`(1 つの論証ファイルの対象をまとめ、ファイルはパスの順、ファイルの中は
  ブロックを宣言した順)、`id` のいずれかである。一覧は状態ごとの節を保ち、並び順は各節の中に適用する。
  対話的なレビューは全体をこの順に辿る。並び順だけでは絞り込みではなく、そのことは示さない。
- 絞り込まないものは `--tag` と同じである。要約の行、数、終了コードは論証全体のものであり、要約の直後の
  行と、対話的なレビューの最初の行が、何を表示しているかを示す。`showing only what is on-hold and is in
  power: 1 of 3 targets and 1 of 1 holds are listed; the line above is of the whole argument` である。
  対話的なレビューの最後の行は、残っている対象のうち一覧に出るものの数を添える。
  `decisions recorded: 1; targets remaining: 2 (1 of them listed)` である。タグだけで絞り込んでいるときは
  `(… of them with #mass)` のままである。
- 対象のノードがなくなった hold は、状態も名前空間も持たない。`--state` か `--namespace` を指定している
  あいだは一覧に出さず、前述の行が hold の総数を示す。タグだけで絞り込んでいるときは、前節のとおり
  レコードのタグで見つかる。
- ポリシーが除外したレコード(「ポリシーが除外したレコード」節)を絞り込むのはタグだけである。`--state` と
  `--namespace` は絞り込まない。これらのフラグで一覧に出ないノードで除外されたレコードも、一覧に出ない hold の
  release も、行の数に含め、`--verbose` では一覧に出す。
- 表示する時点で絞り込みに合わなくなった対象(別の名前空間に移された場合など)は表示せず、そのことを
  示す。`fiat:twin is no longer listed: left out of this walk` である。
- `--all` では、すでに判断した対象には拠るべき 1 つの状態がないので、`--state` は使わず、タグと名前空間の
  絞り込みだけを適用する。並び順は適用する。
- これらのフラグは、`--tag` と同じく、一覧か対話的なレビューと組み合わせる。判断のフラグや
  `--sign-holds` と組み合わせるのは、使い方の誤りである。

## 用語・図・表の一覧: `inka items`

`inka items [--path <dir>] [--kind <kind>]... [--tag <tag>]... [--json]` は、論証の用語・図・表(項目)を、
それを参照するノードとともに一覧する。プロジェクトを読むだけで、何も記録しない。

- すべての項目を id 順に並べる。1 行に種類、id、タグ、表示名を書く。`term rw #aocs  "reaction wheel"` の
  ようになる。その下に次を書く。
  - 図では `file: figures/layout.svg (image/svg+xml)`: プロジェクトルートからのファイルとメディアタイプ。
  - `referred to by: wheels, …`: description がその項目を参照するノード(id 順)。
  - `reached through other items by: …`: ほかの項目の本文を通してだけその項目に届くノード。項目が
    変わると、こちらのノードへの受け入れも古くなる。
  - `referred to in the items: …`: 本文がその項目を参照する項目。
  - どのノードも参照せず、届きもしない項目では `referred to by no node`。どこからも参照されないことは
    `inka check` の warning であり、一覧はその項目も挙げる。
- `--kind term`・`--kind figure`・`--kind table` は、その種類の項目に絞る。複数回指定すると、そのどれかの
  種類の項目になる。ほかの値は使い方の誤りである。
- `--tag <tag>` は、そのタグを持つ項目に絞る。`#` は付けても付けなくてもよい。複数指定すると、すべてを
  持つ項目になる。`inka review --tag` と同じである(「タグで絞り込む」)。項目の下に挙げるノードは絞らない。
- `--path` はプロジェクトのディレクトリで、省くとカレントディレクトリである。
- 読み込めないプロジェクトは、プロジェクトを読み込むほかのコマンドと同じく標準エラーに報告し、何も
  一覧せず、終了コードは 1 になる。
- `--json` は、同じ一覧を 1 つの文書 `{"items": [...]}` として、同じ順で書く。各要素は次を持つ。
  `kind`(`term`・`figure`・`table`)、`id`、`name`(表示名)、`tags`(`#` なし、書かれた順)、`body`(値と
  参照を展開したもの)、`comment`(項目へのコメント。なければ `null`)、`figure`(用語と表では `null`。図では
  `file`・`media_type`・`digest` を持つオブジェクトで、`digest` はファイルのバイト列の `"sha256:<hex>"`)、
  `references`(本文が参照する項目の id を、最初に現れる順に 1 回ずつ)、`referred_by` と `reached_by`
  (上の 2 行のノードの id、id 順)、`referred_by_items`(本文がその項目を参照する項目の id、id 順)。
  最後の 3 つは一覧の絞り込みを受けない: `--kind` や `--tag` で一覧から外れた項目も、一覧にある項目を
  参照していれば、そこに挙がる。項目のない論証では `{"items": []}` になる。

## `inka export` の中の項目

`inka export` は論証を cytoscape の `elements` として書く。項目はノードとそのエッジのあとに置くので、
項目のない論証の出力は以前と変わらない。

- 項目は、`data` に `id`、`item`(`term`・`figure`・`table`)、`name`、`body`、`tags`、コメントがあれば
  `comment`、図では `file`・`media_type`・`digest` を持つ `figure` を持つ要素である。`mode` は持たない。
  項目は論証のノードではないので、グラフを描く利用者は `item` を持つ要素を除く。
- 参照は `"kind": "reference"` のエッジ要素である。テキストに `{@id}` を持つノードか項目から、それが指す
  項目へ向かい、id は `source@>target` である。テキストが同じ項目を何度指しても、組ごとに 1 つである。
- 項目は id 順に並ぶ。参照はそのあとに続く。ノードの参照をノードの順に、次に項目の参照を id 順に置き、
  それぞれの中では、テキストに最初に現れる順である。

## 不変条件ではないもの

- 色と、使い方の誤りの正確な文面。後者は引数の解析器のものである。

## 参照

- `spec.md` の「レコード」(判断が追記するレコード)、「記録」(何を記録できるか)、「本人確認」(`frontend`
  の値、署名)、「フロントエンド」(1 つの core、2 つの関数)、「評価の意味論」(全体の結果を不合格にする hold、
  レコードの行と履歴の照合)
- `web-ui.md` の「言葉」(操作の名前)と「判断の記録」
