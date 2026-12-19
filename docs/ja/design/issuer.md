# inka — 発行者

発行者 (issuer) は、利用者がログインしたことをプロバイダに確かめてから、デバイスの鍵に証明書を出し、出した証明書を
すべて公開ログに記録する。inka プロジェクトが `https://issuer.inka-project.org` で運用し、このリポジトリの
`issuer/` からビルドした Cloudflare Worker として動く。証明書が inka にとって何を意味し、inka がそれをどう検証するかは
仕様 (`spec.md` の Identity) にある。
英語版(正): [English](https://www.space.t.u-tokyo.ac.jp/inka/design/issuer/)

## コード

- `issuer/core` (クレート `inka-issuer`) にロジックのすべてを置く。リクエストの読み取り、チャレンジへの署名の確認、
  GitHub でのログインの確認、証明書の組み立てと更新、ログの行、変換したアカウント番号、レート制限、ルートとその応答、
  SQL である。ネイティブでビルドし、テストする。
- `issuer/worker` (クレート `inka-issuer-worker`) は、それを Cloudflare につなぐ。D1 データベース、`fetch`、
  レート制限、シークレット、時計である。`worker-build` で `wasm32-unknown-unknown` 向けにビルドする。
- `issuer/migrations` に D1 のテーブルを、`issuer/wrangler.toml` に Worker の設定を置く。
- `issuer/` は独立した Cargo ワークスペースで、`Cargo.lock` も別に持つ。Worker は wasm32 向けにしかビルドできず、
  workers-rs とその wasm-bindgen を連れてくる。ルートのワークスペースのメンバーにすると、それらが inka の
  ロックファイルに入り、inka が配布するものへの `cargo deny` に入り、inka には要るが発行者には要らない 3 つの OS
  でのビルドとテストにも入る。発行者は inka-core と同じバージョンの `ssh-key` を使い、テストでは inka-core そのものを
  dev-dependency にする。発行者が出した証明書を inka-core がそこで検証し、その下で署名した記録も検証するので、
  両者が気づかれずにずれることはない。ワークフロー `issuer.yaml` がビルド、lint、テストをする。

## API

応答はすべて JSON で、成功したときのステータスは 200 である。エラーは `{"error": <コード>, "message": <文>}` で、
それぞれのステータスを持つ。メッセージは何が誤っていたかを述べ、リクエストの中身は引用しない。応答はキャッシュさせない。

| リクエスト | 応答 |
| --- | --- |
| `POST /challenge` | `{"challenge", "expires_at"}`: 1 回限りの値と、その期限 (Unix 秒)。 |
| `POST /certificate` | `{"certificate"}`: 証明書。コメントのない OpenSSH の 1 行。 |
| `POST /renew` | `{"certificate"}`: 渡した証明書に代わる新しい証明書。形は `POST /certificate` の応答と同じ。 |
| `POST /keys` | `{"keys"}`: ログインしたアカウントで証明された鍵 ([鍵を止める](#鍵を止める))。 |
| `POST /stop` | `{"row"}`: 鍵を止めた公開ログの行 ([鍵を止める](#鍵を止める))。 |
| `POST /google/device` | Google のデバイスフローの開始を、そのまま返す ([Google でのログイン](#google-でのログイン))。 |
| `POST /google/token` | 利用者がコードを入力し終えたら `{"access_token"}` ([Google でのログイン](#google-でのログイン))。 |
| `POST /github/web/token` | リダイレクトのコードと引き換えの、レビュー用アプリのトークン ([ブラウザからのログイン](#ブラウザからのログイン))。 |
| `POST /github/web/refresh` | リフレッシュトークンと引き換えの、レビュー用アプリの新しいトークン ([ブラウザからのログイン](#ブラウザからのログイン))。 |
| `GET /log?after=<seq>&limit=<n>` | `{"rows", "next_after"}`: `after` より後の行を順に `limit` 行まで。 |
| `GET /log/certificate/<hash>` | そのハッシュの証明書の行。なければ 404。 |
| `GET /log/key/<fingerprint>` | `{"rows"}`: そのフィンガープリントの鍵の行を順に。 |
| `GET /issuer-key` | `{"current", "next", "renewable", "not_renewable"}`: 発行者の鍵 ([鍵](#鍵))。 |

- チャレンジは 32 バイトの乱数を小文字の 16 進で書いたもの。5 分以内に 1 回だけ使える。期限と比べる時刻は、
  リクエストが始まった時刻ではなく、`POST /certificate` や `POST /renew` の本文を受け取り終えた時刻である。
- `POST /certificate` の本文 (16 KiB まで):

  ```json
  {
    "public_key": "ssh-ed25519 AAAA…",
    "challenge": "<POST /challenge の値>",
    "signature": "<sshsig の blob を base64 で>",
    "login": {"provider": "github", "access_token": "<inka の GitHub のログイン用アプリ のデバイスフローで得たもの>"},
    "display_name": "Iwata Taro"
  }
  ```

  `public_key` はデバイスの ed25519 公開鍵。`signature` はその鍵がチャレンジの文字列に、名前空間
  `certificate-request@inka-project.org` で作った sshsig で、記録の `sig` と同じく、バイナリの blob を 1 行の
  base64 で書いたもの。`display_name` は省いてよい。
- 発行者は `POST /certificate` に次の順で答える。どこかで失敗すると、証明書を出さずに終わる。
  1. リクエストを、その接続元アドレスのレート制限にかける (429 `rate_limited`)。本文はそれより前には読まない。
  2. 本文をストリームとして読み、16 KiB を超えた時点で読むのをやめる (413 `too_large`。それより大きい
     `Content-Length` は何も読む前に断る)。続けてデバイスの鍵を読む。鍵は ed25519 でなければならない。
  3. チャレンジへの署名を確かめる (400 `signature`)。署名が誤っていても、チャレンジは使われずに残る。
  4. 鍵が止められていないことを確かめる (403 `key_stopped`)。チャレンジは使われずに残る。inka はそのとき新しい鍵を
     作り、同じトークンでその鍵の証明書を求める (`cli.md` の `inka auth`)。
  5. チャレンジを取り出し、1 回しか使えないようにする (知らない、使用済み、期限切れのときは 400 `challenge`)。
  6. トークンが inka のログイン用アプリ に与えられたものかを、app の client id と client secret を使って GitHub の
     `POST /applications/{client_id}/token` に尋ねる。ほかの app のトークンや、GitHub が知らないトークンは 401
     `login_refused` になり、GitHub にそれ以上は尋ねない。
  7. トークンで GitHub の `GET /user` を呼び、ログイン名、アカウント番号、プロフィール名を得る。手順 6 で示された
     アカウントと同じでなければならない。GitHub が受け付けないトークンは 401 `login_refused`、GitHub が失敗した
     ときは 502 `provider`。
  8. ログイン名が inka のレビュアー名になれるかを確かめる (422 `reviewer_name`)。`con` のような Windows の
     デバイス名はなれない。
  9. 証明書を出し、その行をログに追記し、鍵ごとに変換したアカウント番号を保存して、証明書を返す。
- `POST /renew` の本文 (16 KiB まで):

  ```json
  {
    "certificate": "ssh-ed25519-cert-v01@openssh.com AAAA…",
    "challenge": "<POST /challenge の値>",
    "signature": "<sshsig の blob を base64 で>"
  }
  ```

  `certificate` はデバイスが持つ証明書で、発行者が出したままのもの。`signature` は証明された鍵がチャレンジの
  文字列に、名前空間 `certificate-renewal@inka-project.org` で作った sshsig で、形は `POST /certificate` と同じ。
  名前空間を申請のものと分けるのは、一方のルートのために作った証明がほかのルートに使えないようにするためである。
- 更新ではプロバイダに何も尋ねない。デバイスは証明された鍵を持つことを示し、誰の証明書で、ログインがいつだったかは
  証明書そのものが示す ([更新](#更新))。発行者は `POST /renew` に次の順で答える。時刻はすべて本文を受け取り終えた
  ときに読んだもので、どこかで失敗すると、証明書を出さずに終わる。
  1. リクエストを、その接続元アドレスのレート制限にかける (429 `rate_limited`)。本文はそれより前には読まない。
  2. 本文を `POST /certificate` と同じくストリームとして読む (413 `too_large`)。
  3. 証明書を確かめる (400 `certificate`)。critical option のない ed25519 鍵の OpenSSH ユーザー証明書で、発行者の
     現在の鍵か `RENEWABLE_ISSUER_KEYS` の鍵で署名され、`UNRENEWABLE_ISSUER_KEYS` の鍵で署名されておらず、
     期限が切れておらず、いま有効で、プリンシパルが 1 つで、表示名を持つこと。
  4. 証明書の `logged-in` の日の始まりから 90 日経っていないことを確かめる (403 `login_expired`)。この拡張が
     ない証明書や、日付でない値を持つ証明書も同じく断る。
  5. チャレンジへの署名を確かめる (400 `signature`)。署名が誤っていても、チャレンジは使われずに残る。
  6. 証明書が公開ログにあることを確かめる (400 `certificate`)。発行者が記録していないものは発行者が出したものでは
     なく、更新しない。
  7. 鍵が止められていないことを確かめる (403 `key_stopped`)。
  8. チャレンジを取り出し、1 回しか使えないようにする (400 `challenge`)。
  9. 新しい証明書を出し、その行をログに追記して、返す。`POST /certificate` の手順 9 と同じである。変換した
     アカウント番号はすでに保存してあるので、新しく保存するものはない。
- `GET /log` は `limit` を省くと 100 行、最大 500 行を返す。ページが埋まったときは `next_after` が次のページの
  `after` で、そうでなければ `null` である。`GET /log/key/` は最大 1000 行を返す。`/log/certificate/` の
  ハッシュはログが持つ形のもの。`/log/key/` のフィンガープリントは OpenSSH が表示する `SHA256:…` で、その `/` と
  `+` はパーセントエンコードしてもしなくてもよい。
- `GET /issuer-key` は、署名に使う現在の鍵と、昇格するまで何にも署名しない次の鍵を、それぞれ
  `{"slot", "public_key"}` で示す (`next` は `null` のこともある)。[更新](#更新) のリスト `renewable` と
  `not_renewable` も、OpenSSH の行の公開鍵で示す ([鍵](#鍵) を参照)。誰でも `crate/inka-core/issuer-keys` と
  見比べられる。
- Google でのログインは、`login` に `{"provider": "google", "access_token": "<POST /google/token から>"}` を
  入れる。`POST /certificate`、`POST /keys`、`POST /stop` のどれでも同じである。そのとき手順 6 から 8 は
  [Google でのログイン](#google-でのログイン) のとおりで、ほかの手順は同じである。
- ブラウザで直接開くアプリからのログインは、`login` に
  `{"provider": "github-web", "access_token": "<レビュー用アプリのアクセストークン>"}` を入れる。
  `POST /certificate`、`POST /keys`、`POST /stop` のどれでも同じである。そのとき手順 6 は、ログイン用アプリでは
  なくレビュー用アプリの client id とシークレットでトークンを確かめる。ほかの手順は同じで、証明書の key id は
  `inka auth` と同じく `github:<アカウント番号>` になる ([ブラウザからのログイン](#ブラウザからのログイン))。

## Google でのログイン

GitHub のアカウントを持たない人は Google でログインする (#470)。Google のデバイスフローは、GitHub のものと違って
最後に client secret を要する。inka はシークレットを持たないので、発行者が inka の代わりにフローを進め、inka は
発行者とだけ話す。

1. `POST /google/device` (本文なし) は、Google の `https://oauth2.googleapis.com/device/code` に client id と
   スコープ `openid email` を渡し、Google の応答
   `{"device_code", "user_code", "verification_url", "expires_in", "interval"}` をそのまま返す。デバイスコードは
   client secret がなければ何にも使えない。
2. 利用者はページを開いてコードを入力する。その間 inka は、間隔をあけて `POST /google/token` に
   `{"device_code": "…"}` (16 KiB まで) を送る。発行者は Google の `https://oauth2.googleapis.com/token` に
   client id、client secret、デバイスコードを渡し、Google の答えに応じて返す。コードの入力までは 400
   `authorization_pending`、問い合わせが多すぎれば 400 `slow_down` (inka はそのたびに 5 秒長く待つ)、利用者が
   断れば 403 `access_denied`、コードが期限切れか Google のものでなければ 400 `expired_token`、それ以外は 502
   `provider` である。入力が済めば `{"access_token"}`、つまりアクセストークンだけを返す。Google の ID トークンと
   リフレッシュトークンは誰にも渡さず、どこにも残さない。
3. inka は GitHub のときと同じく、アクセストークンを `login` に入れて送る。発行者は GitHub の手順 6 と 7 の代わりに、
   Google の `https://oauth2.googleapis.com/tokeninfo` に TLS で尋ねる。トークンは URL ではなく本文に入れる。答えの
   `aud` (`azp` があればそれも) が inka のクライアントでなければ、Google が受け付けないトークンと同じく 401
   `login_refused` で断る。`sub` がアカウント ID で、10 進の数字でなければならない。`email` は Google が確かめた
   もの (`email_verified`) でなければならず、そうでなければ 403 `email_not_verified` で断る。アカウントのほかの
   情報は読まない。求めるスコープではプロフィール名も得られない。
4. 手順 8 の代わりに、メールアドレスが inka のレビュアー名になれることを確かめる (422 `reviewer_name`)。`@` を
   1 つ含み、ASCII の英字・数字と `.`、`_`、`-`、`+`、`@` からなる 249 文字以下で、`.` で始まらず終わらず、最初の
   `.` より前が Windows のデバイス名でないもの。ほかの文字を含むアドレスは変えずに断る。249 文字までとするのは、
   レビュアーのレコードのファイル名に `.jsonl` を足しても、ファイルシステムが受け付ける 255 バイトに収まるように
   するためである (アドレス自体は 254 文字まである)。

Google でのログインの証明書は、メールアドレスをプリンシパル (レビュアー名) に、`google:<sub>` を key id に持つ。
表示名は渡されたもの、なければメールアドレスである。GitHub のログイン名は `@` を含められないので、Google の
レビュアー名が GitHub のものと重なることはない。アカウントは `google:<sub>` として変換して保存するので、Google
アカウントの持ち主は、Google でログインしたときだけ、その鍵を一覧し、止められる。更新はどちらの提供者でも同じで
ある。

`wrangler.toml` の `GOOGLE_CLIENT_ID` が空か、シークレット `GOOGLE_CLIENT_SECRET` がないあいだ ([準備](#準備) の
手順 9)、`POST /google/device`、`POST /google/token` と、Google でのログインを使うすべてのリクエストは
503 `unavailable` を返し、ほかは何も変わらない。読めない client id やシークレットも同じに扱う。

## ブラウザからのログイン

ブラウザで直接開くアプリ (リリース 6、#448) は、ログインした人の名前で、GitHub の API を通してプロジェクトの
リポジトリを読み書きする。そのため、それができるアプリでログインする。`inka auth` のログイン用アプリとは別の
2 つ目の GitHub App、inka の *レビュー用アプリ* である。レビュー用アプリの権限は Contents (読み書き)、
Pull requests (読み書き)、Metadata (読み取り) で、プロジェクトの持ち主がプロジェクトのリポジトリに一度
インストールする。ログイン用アプリは権限を持たないままなので、`inka auth` のトークンは今も何も読み書きできない。

アプリは PKCE つきのリダイレクトでログインし、コードはレビュー用アプリの client secret を持つ発行者を通して
引き換える。

1. アプリはコード検証子を作り、レビュー用アプリの client id、リダイレクト先 `<APP_ORIGIN>/auth/callback`、
   検証子の S256 のチャレンジ、state をつけて、利用者を GitHub の `https://github.com/login/oauth/authorize` に
   送る。検証子と state はそのタブに持つ。
2. GitHub はコードと state をつけてリダイレクトで戻す。アプリは state を確かめ、`POST /github/web/token` を
   `{"code", "code_verifier"}` で呼ぶ (最大 16 KiB)。発行者は GitHub の
   `https://github.com/login/oauth/access_token` に、client id、client secret、コード、検証子、リダイレクト先を
   送って尋ねる。リダイレクト先は発行者が `APP_ORIGIN` から作り、ページからは受け取らない。応答は
   `{"access_token", "expires_in", "refresh_token", "refresh_token_expires_in"}` で、GitHub がコードを受け
   付けなければ 401 `login_refused`、ほかの応答なら 502 `provider` を返す。ユーザーのトークンが期限切れにならない
   設定のアプリはリフレッシュトークンを返さないので、設定の誤りとみなす (502)。
3. アクセストークンが切れる前 (8 時間)、アプリは `POST /github/web/refresh` を `{"refresh_token"}` で呼び、
   発行者は同じエンドポイントに grant `refresh_token` で尋ねる。GitHub はそのたびに新しいリフレッシュトークンを
   返し、古いものは使えなくなる。

発行者はトークンを保存せず、記録もせず、尋ねたページのほかには渡さない。アプリはそれをブラウザに持つ
(`web-ui.md`)。

ページが発行者を呼べるのは、`wrangler.toml` の変数 `APP_ORIGIN` のオリジンからだけである。`Origin` がその
オリジンにちょうど等しいリクエストへの応答には、そのオリジンの `Access-Control-Allow-Origin` をつける。そこからの
プリフライト (`OPTIONS`) には、メソッド `GET, POST` とヘッダー `Content-Type` をつけて 204 で答える。プリフライトを
含むすべての応答に `Vary: Origin` をつける。ほかのオリジンのページには `Access-Control-Allow-Origin` をつけない
ので、そのブラウザは応答を読ませない。資格情報は
何も送らない。発行者は Cookie を使わず、ログインは本文で送る。

`wrangler.toml` の `GITHUB_WEB_CLIENT_ID` が空か、シークレット `GITHUB_WEB_CLIENT_SECRET` か変数 `APP_ORIGIN`
がないか読めないあいだ ([準備](#準備) の手順 10)、`POST /github/web/token`、`POST /github/web/refresh` と、
`github-web` のログインを使うすべてのリクエストは 503 `unavailable` を返し、ほかは何も変わらない。
`APP_ORIGIN` は `https://` とホスト名だけで、その後に何もつけない。

## 証明書

デバイスの鍵の OpenSSH ユーザー証明書 (`spec.md` の Identity):

- プリンシパルはレビュアー名 1 つだけで、GitHub のログイン名か、Google アカウントの確かめられたメールアドレス
  である。
- key id は `github:<アカウント番号>` か `google:<sub>`。
- 拡張 `display-name@inka-project.org` に表示名を入れる。渡されたもの、なければ GitHub のプロフィール名、それもなければ
  ログイン名である。Google では、渡されたもの、なければメールアドレスである。表示名は制御文字を含まない 1 から 100 文字で、前後の空白は落とす。渡されたものがそうでなければ
  断り、プロフィール名がそうでなければ使わない。
- 拡張 `logged-in@inka-project.org` に、発行者が提供者にログインを確かめた日 (UTC) を RFC 3339 の
  `full-date` (`YYYY-MM-DD`) で入れる。発行した時刻の日付である。更新ではそのまま引き継ぐので、証明書はいつも
  持ち主が最後にログインした日を示し、発行者はそれを知るために何も保存しなくてよい。
- `valid after` は発行した時刻の 5 分前で、時計が少し遅れているデバイスでもすぐ使える。`valid before` は発行した
  時刻の 30 日後である。したがって有効期間は 30 日と 5 分で、発行からちょうど 30 日で有効でなくなる。発行した
  時刻は提供者がログインを確かめた後に読み、ログの行の日付も同じ時刻の日付 (UTC) にする。
- critical option も、ほかの拡張も持たない。nonce は乱数で、serial は 0。
- 発行者の現在の鍵で署名する。

inka は `logged-in` 拡張があってもなくても証明書を検証する。拡張を書く前に発行者が出した証明書も検証でき、記録の
検証はこの拡張を読まない。

## 更新

証明書は `POST /renew` で、証明書とその鍵による署名だけで更新する。inka は GitHub のトークンを持たないので、
発行者は GitHub に改めて尋ねられない。新しい証明書は同じ鍵のもので、プリンシパル、key id、表示名、`logged-in` の
日も同じである。有効期間は新しく、発行のときと同じく更新した時刻の 5 分前から 30 日後まで。ログには発行した
証明書と同じく記録する。

- **ログインから 90 日。** `logged-in` の日の始まりから 90 日経たないうちだけ更新する。日付が `D` の証明書は
  UTC の `D + 89` 日の終わりまで更新し、`D + 90` 日の始まりからは 403 `login_expired` で断る。利用者はそこで
  `inka auth` でログインし直す。最後の日に更新すると、さらに 30 日有効な証明書が出るので、デバイスはログインから
  最大でおよそ 120 日署名できる。
- **期限が切れたら更新しない。** 期限が切れた証明書は、わずかに過ぎただけでも更新しない。デバイスはログインし直す。
  inka は証明書に日数が残っているうちに更新する (`cli.md` の `inka auth`)。
- **現在の鍵と、計画した取り替えで置き換えた鍵。** 発行者は、現在の鍵かシークレット `RENEWABLE_ISSUER_KEYS` の
  鍵で署名された証明書を更新し、シークレット `UNRENEWABLE_ISSUER_KEYS` の鍵で署名されたものは決して更新しない。
  後者は前の 2 つより優先し、現在の鍵にも及ぶ。更新した証明書には現在の鍵で署名する。`promote` は置き換える鍵を
  `RENEWABLE_ISSUER_KEYS` に加えるので、計画した鍵の取り替えで誰もログインし直さなくてよい。`emergency` は
  置き換える鍵を `UNRENEWABLE_ISSUER_KEYS` に加え、`RENEWABLE_ISSUER_KEYS` から除くので、他人に知られたかもしれない
  鍵で署名されたものは何も更新せず、そのデバイスはログインし直す。どちらのリストも 1 行に 1 つの OpenSSH の
  ed25519 公開鍵で、`#` の行と空行は読み飛ばす。読めないリストは、ほかのシークレットと同じく、発行者のシークレットを
  要るリクエストをすべて失敗させる。鍵は Worker のシークレットからだけ読み、リクエストからは決して読まない。次の鍵は
  リストになければ対象にしない。`RENEWABLE_ISSUER_KEYS` の鍵はずっと残してよい。最後に署名してから 30 日経てば、
  その鍵の下で更新できる有効な証明書はない。
- **記録したものだけ。** 証明書は公開ログになければならない。盗まれた発行者の鍵で作った証明書を、現在の鍵の
  証明書に洗い替えさせない。
- **止められた鍵は更新しない** ([鍵を止める](#鍵を止める))。

## 鍵を止める

なくしたり盗まれたりしたデバイスの持ち主は、証明書の期限を待たずにその鍵を止める。証明書を求めるときと同じく
アカウントの提供者 (GitHub か Google) でログインする。どのデバイスからでもよく、ログインのほかには何も求めない。鍵を持つデバイスこそ
なくしたものかもしれないからである。inka では `inka auth --stop` で行う (`cli.md` の `inka auth`)。発行者は
自分のページを持たない。

- `POST /keys` と `POST /stop` の本文 (16 KiB まで):

  ```json
  {
    "login": {"provider": "github", "access_token": "<inka の GitHub のログイン用アプリ のデバイスフローで得たもの>"},
    "key_fingerprint": "SHA256:…"
  }
  ```

  止める鍵を示す `key_fingerprint` は `POST /stop` の本文だけに入れる。
- 発行者はどちらにも次の順で答える。リクエストを接続元アドレスのレート制限にかけ (429 `rate_limited`)、本文を
  `POST /certificate` と同じく読み (413 `too_large`。`key_fingerprint` がフィンガープリントでなければ、提供者に
  尋ねる前に 400 `bad_request`)、`POST /certificate` の手順 6 と 7、または [Google でのログイン](#google-でのログイン)
  と同じく提供者にログインを確かめる (401 `login_refused`、502 `provider`)。そのアカウントをテーブル `accounts` と同じく変換し、その値でテーブルにある鍵が、
  そのアカウントで証明された鍵である。
- `POST /keys` は `{"keys": [{"key_fingerprint", "first_certified", "last_certified", "stopped"}, …]}` を、最初の
  証明書の順に返す。鍵ごとに、公開ログにある最初と最後の証明書の日付 (UTC) と、止められた日付 (なければ `null`)
  を、ログ全体から求めて持つ。ほかのアカウントの鍵は決して並べない。inka が読む大きさに応答が収まるよう、並べる
  のは最初に証明された順に最大 1000 個である。
- `POST /stop` は、そのアカウントで証明された鍵なら止める。公開ログに種類 `stop` の行を追記し、
  `{"row": <その行>}` を返す。すでに止められた鍵では何も追記せず、最初に止めた行を返す。ほかのアカウントで
  証明された鍵や、どのアカウントでも証明されていない鍵は 404 `unknown_key` になる。どちらでも同じ応答なので、
  ほかの人の鍵について何もわからない。その鍵がアカウントのものかは、一覧ではなく、その鍵ひとつについて調べる。
- 止められた鍵はもう証明しない。`POST /certificate` と `POST /renew` は 403 `key_stopped` を返す。止めたことを
  取り消す方法はない。行の追記そのものが、その鍵の停止がログにないことを条件にするので、停止より前に確かめた
  要求の証明書も停止のあとには記録されず (403 `key_stopped`)、同時に来た 2 つの停止は 1 行だけを追記する。
  鍵ごとの停止に一意のインデックスもあり、同じことを守る。ログのトリガーは、どの SQL が追記するときでも、
  止めた鍵の証明書の行を拒むので、デプロイが始まったときに前の Worker が受けていた要求も、それを記録できない。
  発行者から読んだログは、各行の種類と証明書のハッシュが合うときだけ受け入れる。証明書の行は小文字の 16 進
  64 桁を持ち、停止の行は持たない。
- その鍵がそれまでに署名した記録は無効にならない。証明書はオフラインではいまも検証できる。共有ブランチの前の
  確認 (#442) が公開ログによってそれを退ける。ほかの記録は `inka eval --signed-by` で人が判断する (`cli.md`)。

## 公開ログ

テーブル `log` は出した証明書ごと、止めた鍵ごとに 1 行を持ち、追記しかしない。行の変更や削除はデータベースが
拒む。1 行が持つのは次のものだけである。

- `seq`: 1 から始まる通し番号。
- `kind`: 証明書を出した行は `certificate`、鍵を止めた行は `stop`。
- `certificate_hash`: 証明書の行では、バイナリの証明書の SHA-256 を小文字の 16 進で書いたもの。止めた行では
  `null`。バイナリの証明書とは、OpenSSH の行の base64 の欄をデコードしたもので、コメントは含まない。したがって
  記録の `cert` のハッシュがその証明書のハッシュになる。
- `key_fingerprint`: デバイスの鍵の SHA-256 フィンガープリント `SHA256:<base64>`。
- `date`: 発行した時刻、または止めた時刻の日付 (UTC) `YYYY-MM-DD`。
- `previous_hash`: 1 つ前の行のハッシュ。最初の行では 0 が 64 個。

行のハッシュは、5 つの行をこの順に並べ、それぞれの後に改行を付け、数は 10 進で書いたものの SHA-256 を、小文字の
16 進で書いたものである。

```text
<seq>\n<certificate_hash>\n<key_fingerprint>\n<date>\n<previous_hash>\n
```

止めた行では 2 行目を `stop` とする。証明書のハッシュは `stop` になりえないので、種類もハッシュに含まれる。
証明書の行のハッシュは、ログが止めた行を持つ前と変わらない。それまでに記録した行も、鎖も変わらない。

そのため、行を変えたり消したりすると次の行で鎖が切れ、ログの写しを持つ人なら誰でも気づける。ログには
アカウントを指すものは何もない。アカウント番号、ログイン名、表示名、メールアドレス、プロバイダのどれも入らない。

## 保存するもの、しないもの

発行者が保存し、記録するのは、公開ログと変換したアカウントの値、それに使われるのを待つ間のチャレンジだけで、
それ以外は何も保存せず、ログにも書かない。D1 データベースのテーブルは次の 3 つで、ほかにはない。

- `challenges`: 渡してまだ使われていないチャレンジと、その期限。使われると消し、期限の切れたものはチャレンジを
  渡すたびにまとめて消す。
- `log`: 公開ログ。
- `accounts`: 鍵のフィンガープリントごとに、その鍵を証明したアカウントを変換したもの。key id
  (`github:<アカウント番号>` か `google:<sub>`) の、
  シークレット `ACCOUNT_HMAC_KEY` による HMAC-SHA256 を小文字の 16 進で書いたもの。2 つのアカウントで証明された
  鍵は 2 行を持つ。デバイスをなくした人が後で自分のアカウントの鍵を探して止められるように残す。公開はしない。

発行者は、アクセストークン、ログイン名、アカウント番号、名前、表示名、メールアドレス、接続元アドレス、証明書の
どれも保存せず、ログにも書かない。Worker はログを 1 行も書かず、`wrangler.toml` で Workers Logs と Logpush を
切っている。

接続を運ぶネットワークの運営者である Cloudflare は、接続元のアドレスを見る。発行者はそのアドレスを保存先に
読み込まず、ログにも書かない。レート制限はそれをメモリの中だけで使う。Cloudflare のレート制限が 1 期間だけ
保つ回数の、キーとしてである。

テスト (`issuer/core/tests/issue.rs`) は同じ SQL を SQLite で動かして証明書を出し、すべてのテーブルを読んで、
これらの値しかないことを確かめる。

## 上限

| 対象 | 上限 |
| --- | --- |
| チャレンジ | 5 分以内に 1 回だけ使える |
| `POST /challenge` と `POST /google/device` のほかの `POST` の本文 | 16 KiB |
| 表示名 | 制御文字を含まない 1 から 100 文字 |
| `GET /log` | 既定 100 行、最大 500 行 |
| `GET /log/key/` | 最大 1000 行 |
| `POST /keys` | 最大 1000 個の鍵 |
| `POST /challenge` | 1 アドレスにつき 1 分に 20 回 |
| `POST /certificate` | 1 アドレスにつき 1 分に 10 回 |
| `POST /renew` | 1 アドレスにつき 1 分に 10 回 |
| `POST /keys`、`POST /stop` | それぞれ 1 アドレスにつき 1 分に 10 回 |
| `POST /google/device` | 1 アドレスにつき 1 分に 20 回 |
| `POST /google/token` | 1 アドレスにつき 1 分に 120 回。1 つのログインは 5 秒以上おきに問い合わせる |
| `POST /github/web/token`、`POST /github/web/refresh` | 合わせて 1 アドレスにつき 1 分に 20 回 |
| 証明書の更新 | `logged-in` の日の始まりから 90 日経たないうち |

レート制限は `wrangler.toml` の Workers Rate Limiting のバインディング `CHALLENGE_LIMIT`、`CERTIFICATE_LIMIT`、
`RENEWAL_LIMIT`、`KEYS_LIMIT`、`STOP_LIMIT`、`GOOGLE_DEVICE_LIMIT`、`GOOGLE_TOKEN_LIMIT`、`GITHUB_WEB_LIMIT` で、
接続元アドレスごとに 60 秒の間の回数を数える。1 つのアドレスの後ろにいる 1 部屋の人が一斉にログインしても足りる
大きさにしてある。上限を超えたリクエストは `Retry-After: 60` 付きの 429 `rate_limited` になり、何も変えない。
チャレンジは保存も使用もされず、提供者にも尋ねない。レート制限そのものが失敗したときはリクエストを通す。
その障害で全員が締め出されないようにするためである。

## 鍵

Worker は次のシークレットと、設定を 1 つ持つ。

- `ISSUER_KEY_A` と `ISSUER_KEY_B`: 証明書に署名する ed25519 の秘密鍵を入れる 2 つのスロット。それぞれ
  `openssl genpkey -algorithm ed25519` が書く PKCS #8 PEM。
- `ISSUER_KEY_SLOT`: `a` か `b` で、署名に使う *現在の* 鍵のスロットを示す。もう一方のスロットには *次の* 鍵が
  あればそれが入る。次の鍵は昇格するまで何にも署名しないので、inka のリリースが先にそれを信頼できる。
- `ACCOUNT_HMAC_KEY`: 32 バイトの乱数の base64。`openssl rand -base64 32` が書くもの。
- `GITHUB_CLIENT_SECRET`: inka の GitHub のログイン用アプリ の client secret。
- `GITHUB_CLIENT_ID`: シークレットではなく `wrangler.toml` の変数。app の client id で、公開してよい。
- `GOOGLE_CLIENT_SECRET`: なくてもよい。inka の Google のログイン用クライアントの client secret。`wrangler.toml` の
  変数 `GOOGLE_CLIENT_ID` がその client id である ([Google でのログイン](#google-でのログイン))。
- `RENEWABLE_ISSUER_KEYS` と `UNRENEWABLE_ISSUER_KEYS` (省いてよい): `POST /renew` が証明書を更新する以前の発行者の
  鍵と、決して更新しない鍵 ([更新](#更新))。中身は公開鍵で、`GET /issuer-key` が示す。シークレットにしているのは、
  `issuer-keys.yaml` がデプロイなしで変えられるようにするためで、ワークフローは `GET /issuer-key` から読み戻す。
  ないときはそれぞれ空である。

これらは、`main` で手で起動するワークフロー `issuer-keys.yaml` が環境 `issuer` で変える。

- 鍵はランナーの上でシェル変数の中に作り、そのまま `wrangler secret put` に渡す。秘密鍵やシークレットはファイルにも
  ログにも書かない。
- ジョブサマリーに出すのは公開鍵とそのフィンガープリントだけである。

操作は次のとおり。

- `setup`: 初回の準備。両方のスロットに鍵を作り、`ACCOUNT_HMAC_KEY` を作り、`a` を現在の鍵とする (この順)。
  Worker が `ISSUER_KEY_SLOT` か `ACCOUNT_HMAC_KEY` をすでに持っているとき、また Worker のシークレットの一覧を
  得られないときは拒む。`ACCOUNT_HMAC_KEY` を入れる前に止まったときは、もう一度実行すればよい。それを入れた後、
  `ISSUER_KEY_SLOT` を入れる前に止まったとき (そこで実行を取り消したときも) は、もう一度実行するだけでは戻らない。
  `ACCOUNT_HMAC_KEY` があるので拒まれるからである。Cloudflare アカウントにログインして、手で次のように戻す。
  1. `npx wrangler secret list --name inka-issuer` が `ACCOUNT_HMAC_KEY` を示し、`ISSUER_KEY_SLOT` を示さないこと、
     `GET /issuer-key` が 500 を返すことを確かめる。このとき証明書は 1 枚も出ておらず、その `ACCOUNT_HMAC_KEY` で
     変換されたものはない。
  2. `npx wrangler secret delete ACCOUNT_HMAC_KEY --name inka-issuer` で消す。
  3. `setup` をもう一度実行する。

  `ISSUER_KEY_SLOT` が示されているときは、決してこうしない。Worker が証明書を出したかもしれず、新しい
  `ACCOUNT_HMAC_KEY` ではそのアカウントを探せなくなる。
- `make-next`: 現在でない方のスロットに新しい次の鍵を作る。現在の鍵には触れない。Worker がすでに次の鍵を
  持っていれば拒む。`replace-next-public-key` にその鍵を渡したときだけ、それを置き換え、サマリーにそう書く。
- `promote`: 次の鍵を現在の鍵にする。`next-public-key` に渡した鍵が Worker の次の鍵であり、inka の最新の
  リリースがそれを `crate/inka-core/issuer-keys` に含めていなければ拒む。その鍵が `UNRENEWABLE_ISSUER_KEYS` に
  あるときも拒む。スロットを切り替える前に、その時点の現在の鍵を、すでにある鍵とともに (`UNRENEWABLE_ISSUER_KEYS`
  の鍵を除いて) `RENEWABLE_ISSUER_KEYS` に入れる。
- `emergency`: まず、その時点の現在の鍵を `UNRENEWABLE_ISSUER_KEYS` に入れ、それを除いた `RENEWABLE_ISSUER_KEYS`
  を入れる。そのときから、その鍵がまだ署名しているあいだも、その鍵の下の証明書は更新しない。続けて、現在でない方の
  スロットに新しい鍵を作り、すぐに現在の鍵にする。
- `github-client-secret`: 環境のシークレット `INKA_OAUTH_CLIENT_SECRET` を Worker の `GITHUB_CLIENT_SECRET` に入れる。

`ACCOUNT_HMAC_KEY` は `setup` で 1 度だけ作る。新しくすると、すでに証明した鍵のアカウントを探せなくなる。

### 発行者の鍵を取り替える

鍵は 2 段階で取り替え、その間に inka を 1 度リリースする。古い鍵を信頼する inka のあとに、新しい鍵を信頼する inka
が出てから、発行者が新しい鍵で署名するようにするためである。

1. `issuer-keys.yaml` を `make-next` で実行し、ジョブサマリーの公開鍵を写す。Worker がすでに次の鍵を持って
   いれば拒まれる。その鍵を昇格させるか、捨てるなら `replace-next-public-key` にその鍵を渡す。
2. その行を、プルリクエストで `crate/inka-core/issuer-keys` の既存の鍵の下に加える。古い鍵は残す。その下で
   証明された記録は検証できたままになる。
3. inka をリリースし ([RELEASING.ja.md](https://github.com/ut-issl/inka/blob/main/RELEASING.ja.md))、新しい発行者の
   鍵を信頼することをリリースノートに書く。`app-deploy.yaml` も `main` で実行する。ブラウザで直接開くアプリは、
   デプロイしたコミットの発行者の鍵でビルドされ、それを `https://app.inka-project.org/issuer-keys` で配る。
4. 利用者が更新する時間を置く。そのリリースより古い inka は、新しい鍵が署名したものを信頼しない。
5. `issuer-keys.yaml` を `promote` で実行し、`next-public-key` にその公開鍵を渡す。Worker の次の鍵がその鍵であり、
   最新のリリースがそれを含み、ブラウザで直接開くアプリが配る発行者の鍵にそれがあることを確かめ、古い鍵を
   `RENEWABLE_ISSUER_KEYS` に入れてから、新しい鍵を現在の鍵にする。コマンドラインだけを使っているときも、
   アプリの確認は省かない。ブラウザで直接開くアプリは inka がデプロイするものの一部であり、それに届かないか、
   古い鍵を配っている間は `promote` は断られ、古い鍵が署名を続ける。`app-deploy.yaml` でデプロイしてから
   `promote` をもう一度実行する。`promote` とアプリのデプロイは同時には走らない(一方がもう一方を待つ)ので、
   確認が読んだ鍵は、鍵を現在の鍵にする時点で配られている鍵である。`emergency` はこれを確かめず、アプリの
   デプロイのグループも取らない。
6. ブラウザで直接開くアプリの利用者に、タブを読み直すよう伝える。手順 3 のデプロイより前に開いたタブは、
   読み込んだ core を持ち続け、それは新しい鍵を信頼しない。そのタブは、新しい鍵の下の証明書に出会うと読み直す
   よう伝え、何も消さない。
7. `GET /issuer-key` がそれを `current` として示し、古い鍵を `renewable` に示すことを確かめる。古い鍵はもう一方の
   スロットに `next` として残り、何にも署名しない。古い鍵が署名した証明書は新しい鍵の下で更新されるので、取り替えの
   ために誰もログインし直さなくてよい。新しい次の鍵を作るときは、`GET /issuer-key` が示すその古い鍵を
   `replace-next-public-key` に渡して `make-next` を実行する。名前を挙げていない次の鍵を `make-next` は上書きしない。

一度でも現在の鍵だった鍵は、`crate/inka-core/issuer-keys` にずっと残す。その下で証明された記録は検証できなければ
ならず、inka が信頼するのはそのファイルの鍵だけだからである。手順 7 で `make-next` が置き換える鍵はこれにあたる。
ファイルから消してよいのは、一度も昇格しないまま `make-next` に置き換えられた次の鍵だけである。その鍵は何にも署名して
おらず、それを含めたリリースは、使われることのない鍵を含めたことになる。

鍵を作る操作はどれも、`ISSUER_KEY_SLOT` を変える前に、鍵を作り、その公開鍵を書き出し、Worker に入れることを
済ませる。失敗した実行は、それ以上スロットを変えない。`promote` と `emergency` が `ISSUER_KEY_SLOT` を変えるのは、
それらと [更新](#更新) のリストをすべて入れた後だけである。リストは最初に入れ、後の手順が失敗しても元に戻さない。

- `RENEWABLE_ISSUER_KEYS` を入れた後で `promote` が失敗すると、まだ現在の鍵が更新の対象として残る。現在の鍵は
  もともと更新の対象なので、何も変わらない。`promote` をもう一度実行する。
- `UNRENEWABLE_ISSUER_KEYS` を入れた後で `emergency` が失敗すると、古い鍵は現在の鍵のまま署名を続けるが、その下の
  証明書は、新しく出したものも含めて更新されない。デバイスは証明書の期限まで署名し、その後ログインし直す。これは
  緊急時に求めることなので、[現在の鍵が他人に知られたおそれがあるとき](#現在の鍵が他人に知られたおそれがあるとき)
  のとおり、緊急の取り替えをやり遂げて回復する。

初回の `setup` は両方のスロットを一度に作る。両方の公開鍵を `issuer-keys` に加え、証明書に頼る前に inka を
リリースする。そのリリースは次の鍵も含むので、最初の取り替えは手順 4 から始められる。

### 現在の鍵が他人に知られたおそれがあるとき

1. `issuer-keys.yaml` の `promote` の実行がアプリのデプロイを待っているときは、先にそれを取り消す。この
   ワークフローの操作は 1 つずつ走るので、緊急の取り替えはその後ろで待つことになる。待っている昇格は、まだ何も
   変えていない。そのうえで `issuer-keys.yaml` を `emergency` で実行する。まず古い鍵を
   `UNRENEWABLE_ISSUER_KEYS` に入れるので、その鍵の下の証明書は更新されない。続けて発行者はすぐに新しい鍵で署名し、古い鍵はもう何にも署名しない。
   `GET /issuer-key` が古い鍵を `not_renewable` に示し、`renewable` に示さないことを確かめる。そのデバイスは
   `inka auth` でログインし直す。

   実行が失敗したときは、ジョブのサマリーと `GET /issuer-key` を読む。`not_renewable` が古い鍵を示すのに `current`
   がまだ古い鍵なら、リストは変わったが、新しい鍵は作られていないか、切り替わっていない。リストは変わったまま
   である。`emergency` をもう一度実行する。古い鍵をもう一度リストに入れても何も変わらず、もう一方のスロットに新しい
   鍵を作り (失敗した実行が残したものは置き換える)、それに切り替える。`not_renewable` がまだ古い鍵を示さないなら、
   何も変わっていない。どちらの場合も、`current` が新しい鍵であること、`not_renewable` が古い鍵を示し、`renewable`
   が示さないことを改めて確かめる。
2. 新しい公開鍵をプルリクエストで `crate/inka-core/issuer-keys` に加え、すぐに inka をリリースする。利用者が
   更新するまで、その inka は発行者が出す証明書を信頼しない。プルリクエストをマージしたら、すぐに
   `app-deploy.yaml` も実行する。デプロイするまでは、ブラウザで直接開くアプリもそれを信頼せず、証明書を更新する
   ブラウザは持っている証明書を残して、その期限まで使う。古いバンドルをデプロイし直しても、発行者は新しい鍵でしか
   署名しないので役に立たない。そのあと、利用者にアプリのタブを読み直すよう伝える。デプロイより前に開いたタブは
   その core を持ち続け、新しい鍵の下の証明書に出会うと読み直すよう伝える。
3. 古い鍵は `issuer-keys` に残し、その下で証明された記録が検証できたままにする。その鍵の下の証明書をどう扱うかを
   issue で決める。発行者が記録した証明書は発行者が出したもので、古い鍵の下の証明書で公開ログにないものは、
   発行者が出したものではない。

## デプロイ

Worker のデプロイは、同じく `main` で手で起動し、環境 `issuer` で動くワークフロー `issuer-deploy.yaml` がする。
`wrangler.toml` のプレースホルダーが残っていれば拒み、まだ適用していない D1 のマイグレーションを適用し、
そのコミットからビルドした Worker をデプロイする。inka をリリースしても発行者はデプロイされない。

発行者についてのプライバシーポリシーと利用規約は、サイトの `https://inka-project.org/privacy/` と `/terms/`
(と `/ja/privacy/`、`/ja/terms/`)にあり、そのページは `homepage/public` にある。サイトは発行者とは別の Worker `inka-site` で、それらのファイルだけを配る。
デプロイは、ワークフロー `site-deploy.yaml` を `main` で手で起動し、環境 `site` で動かす。ブラウザで直接開く
アプリの `app-deploy.yaml` も同じである。この 2 つの静的な Worker は、D1 の権限のない専用のトークンでデプロイする
(「準備」の手順 11)。発行者が
受け取るもの、保存するものを変えるときは、同じプルリクエストでポリシーも変え、マージしたあと
`issuer-deploy.yaml` に加えて `site-deploy.yaml` も動かして、公開しているポリシーをデプロイした発行者のものに
そろえる。

## 発行者を変えられる人

発行者の秘密鍵を使えるのは発行者の関数だけである。鍵は Worker のシークレットで、Cloudflare はそれを Worker にしか
渡さず、入れたメンテナにも見せない。関数やその設定を変えられるのは、inka をリリースできる人である。

- コードと `wrangler.toml` は、保護された `main` へのプルリクエストでしか変えられない。
- 鍵とデプロイは `issuer-keys.yaml` と `issuer-deploy.yaml` を通り、これらは環境 `issuer` でしか動かない。その環境の
  必須レビュアーは inka をリリースできる人で、D1 のデータベースに届く Cloudflare の API トークンを持つのはその環境
  だけである。
- 静的な Worker (サイトと、ブラウザで直接開くアプリ) は、必須レビュアーが同じ環境 `site` で、D1 の権限のない
  トークンでデプロイする。このトークンでは、Cloudflare の API を通して D1 のデータベースに届かない。ただし
  Cloudflare は *Workers Scripts: Edit* を Worker ごとではなくアカウント全体に与えるので、このトークンでも発行者の
  Worker のコードを置き換え、そのシークレットを変えられる。そうして置き換えた Worker は、発行者のデータベースと鍵で
  動く。専用のトークンにするのは、それが漏れてもデータベースに直接は届かないようにするためで、残りは `issuer` と
  同じく `site` の必須レビュアーが守る。アプリから配るコードが、ブラウザがそこに持つ GitHub のトークンと鍵で
  できることと、レビューしていないものが配られたときに対応をどう始めるかは、`web-ui.md` の「アプリのデプロイと運用」にある。
- Worker を動かす Cloudflare アカウントのメンバーは、inka をリリースできる人だけである。
- GitHub のログイン用アプリは組織 inka-project のもので、組織のオーナーが管理する。
- Google のログイン用クライアントは、inka をリリースできる人がオーナーである Google Cloud のプロジェクトに属する。

その全員が、GitHub (組織の設定で必須にする) でも Cloudflare (アカウントで必須にする) でも 2段階認証を使う。

## 準備

inka をリリースできるメンテナが、次の順で 1 度だけ行う。

1. **Cloudflare アカウント。** inka をリリースできる人だけが属し、全員が 2段階認証を使うアカウントを使う。
   アカウントの設定で 2段階認証を必須にする。ゾーン `inka-project.org` がなければアカウントに加える。
2. **D1 データベース。** そのアカウントにログインして `npx wrangler d1 create inka-issuer` を実行し、表示された
   `database_id` を `issuer/wrangler.toml` のプレースホルダーと置き換える。
3. **GitHub のログイン用アプリ。** 組織 inka-project の設定の Developer settings → GitHub Apps で、GitHub App を作る
   (inka のものは *inka-login*)。ホームページは `https://github.com/ut-issl/inka`、コールバック URL はなし、
   *Expire user authorization tokens* と *Enable Device Flow* は有効、webhook は無効、権限は何も与えず、どのアカウントにも
   インストールできるようにする。リポジトリを自動で操作するアプリとは分ける。ログインで知るのは利用者が誰かだけなので、
   レビューする人の端末に渡るトークンはほかに何もできず、8 時間以内に切れる。デバイスフローは、client secret なしでトークンを
   更新できる 6 か月有効のリフレッシュトークンも返すが、`inka auth` (#438) はアクセストークンを発行者への 1 回の依頼にだけ使い、
   どちらも保存しない。その client id を `issuer/wrangler.toml` の
   `GITHUB_CLIENT_ID` のプレースホルダーと置き換える。client id は公開してよく、inka に組み込む (#438)。client secret を
   作り、手順 5 のためだけに控えておく。秘密鍵は要らない。
4. **プルリクエスト。** 手順 2 と 3 のプレースホルダーの置き換えをプルリクエストでマージする。デプロイの
   ワークフローはプレースホルダーのままでは動かない。
5. **API トークンと GitHub の環境。** Cloudflare のダッシュボードの My Profile → API Tokens で、そのアカウント
   だけに対するトークンを作る。権限は *Workers Scripts: Edit*、*D1: Edit* と、ゾーン `inka-project.org` に対する
   *Workers Routes: Edit* と *DNS: Edit* (カスタムドメインは自分の DNS レコードを作る) で、ほかの権限は与えない。
   GitHub の Settings → Environments で `issuer` を作る。必須レビュアーに inka をリリースできる人を加え、2 人以上に
   なったら *Prevent self-review* を有効にし、デプロイできるブランチを `main` に限る。トークンを環境のシークレット
   `CLOUDFLARE_API_TOKEN` に、app の client secret を環境のシークレット `INKA_OAUTH_CLIENT_SECRET` に、Cloudflare
   のアカウント ID を環境の変数 `CLOUDFLARE_ACCOUNT_ID` に入れる。
6. **デプロイ。** `issuer-deploy.yaml` を実行する。テーブルと、`issuer.inka-project.org` の Worker が、レート制限
   とともにできる (`wrangler.toml` のルートがカスタムドメインを作る)。
7. **シークレット。** `issuer-keys.yaml` を `github-client-secret` で実行し、もう要らない環境のシークレット
   `INKA_OAUTH_CLIENT_SECRET` を消す。続けて `setup` で実行する。
8. **信頼。** `setup` のサマリーにある 2 つの公開鍵をプルリクエストで `crate/inka-core/issuer-keys` に加え、
   `GET /issuer-key` が同じ鍵を示すことを確かめて、inka をリリースする。
9. **Google でのログイン。** ほかより後でよい。それまで Google でのログインは、準備されていないとして断られる。
   1. Google Cloud のコンソールで、inka のログインだけに使うプロジェクトを作る (inka のものは *inka-login*)。
      オーナーは inka をリリースできる人にする。
   2. Google Auth Platform (OAuth 同意画面) で、対象を *External* にし、アプリ名 inka、ホームページ
      `https://github.com/ut-issl/inka`、メンテナのサポート用アドレスを入れる。スコープは `openid` と
      `.../auth/userinfo.email` だけを加える。どちらも機密性の高いスコープではないので、Google の審査は要らない。
      アプリを公開する (*In production*)。*Testing* のままでは、登録したテストユーザーしかログインできない。
   3. Clients で、種類 *TVs and Limited Input devices* の OAuth クライアントを作る。デバイスフローを使えるのは
      この種類だけである。
   4. その client id をプルリクエストで `issuer/wrangler.toml` の `GOOGLE_CLIENT_ID` に入れる。公開してよい。
      client secret は環境 `issuer` のシークレット `INKA_GOOGLE_CLIENT_SECRET` に入れる。
   5. プルリクエストをマージしたら `issuer-deploy.yaml` を実行し、続けて `issuer-keys.yaml` を
      `google-client-secret` で実行して、もう要らない環境のシークレット `INKA_GOOGLE_CLIENT_SECRET` を消す。
   6. `inka auth --provider google` でログインし、その証明書で署名したレコードが検証できることを確かめる。
10. **ブラウザからのログイン。** ほかより後でよい。それまでブラウザからのログインは、準備されていないとして
    断られる。
    1. organization inka-project の設定の Developer settings → GitHub Apps で、レビュー用アプリを作る (inka の
       ものは *inka-review*)。ホームページ `https://inka-project.org`、コールバック URL
       `https://app.inka-project.org/auth/callback`、*Expire user authorization tokens* は有効、*Request user
       authorization (OAuth) during installation* は無効、Webhook なし。リポジトリの権限は Contents の読み書き、
       Pull requests の読み書き、Metadata の読み取りだけにする。どのプロジェクトもインストールできるよう、公開に
       する。
    2. その client id をプルリクエストで `issuer/wrangler.toml` の `GITHUB_WEB_CLIENT_ID` に入れる。公開してよい。
       client secret を作り、環境 `issuer` のシークレット `INKA_GITHUB_WEB_CLIENT_SECRET` に入れる。
    3. プルリクエストをマージしたら `issuer-deploy.yaml` を実行し、続けて `issuer-keys.yaml` を
       `github-web-client-secret` で実行して、もう要らない環境のシークレット `INKA_GITHUB_WEB_CLIENT_SECRET` を
       消す。
11. **静的な Worker。** サイト (`site-deploy.yaml`) と、ブラウザで直接開くアプリ (`app-deploy.yaml`) は、発行者の
    ものでない、D1 の権限のない専用のトークンでデプロイする。
    1. Cloudflare のダッシュボードの My Profile → API Tokens で、そのアカウントだけに使えるトークンを作る。権限は
       *Workers Scripts: Edit* と、ゾーン `inka-project.org` の *Workers Routes: Edit*、*DNS: Edit* (カスタム
       ドメインは自分の DNS レコードを作る) である。ほかの権限は与えない。*D1* も与えないので、公開のログと
       アカウントの鍵を持つ D1 のデータベースを、Cloudflare の API を通して読むことも変えることもできない。
       Cloudflare は *Workers Scripts: Edit* をアカウント全体に与えるので、このトークンでも発行者の Worker の
       コードを置き換え、そのシークレットを変えられる ([発行者を変えられる人](#発行者を変えられる人))。
    2. GitHub の Settings → Environments で `site` を作り、必須レビュアーは `issuer` と同じにし、デプロイできる
       ブランチを `main` に限る。トークンを環境のシークレット `CLOUDFLARE_STATIC_API_TOKEN` に、Cloudflare の
       アカウント ID を環境の変数 `CLOUDFLARE_ACCOUNT_ID` に入れる。
    3. `app/app-config.json` の `github_client_id` が、手順 10 のレビュー用アプリのクライアント ID (発行者の
       `GITHUB_WEB_CLIENT_ID`) であることを確かめる。ブラウザは前者で GitHub にログインを頼み、発行者は後者で
       そのコードを交換する。違っていればプルリクエストで直し、先にマージする。
    4. `site-deploy.yaml` と `app-deploy.yaml` を実行する。
