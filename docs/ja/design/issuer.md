# inka — 発行者

発行者 (issuer) は、利用者がログインしたことをプロバイダに確かめてから、デバイスの鍵に証明書を出し、出した証明書を
すべて公開ログに記録する。inka プロジェクトが `https://issuer.inka-project.org` で運用し、このリポジトリの
`issuer/` からビルドした Cloudflare Worker として動く。証明書が inka にとって何を意味し、inka がそれをどう検証するかは
仕様 (`spec.md` の Identity) にある。
英語版(正): [English](https://www.space.t.u-tokyo.ac.jp/inka/design/issuer/)

## コード

- `issuer/core` (クレート `inka-issuer`) にロジックのすべてを置く。リクエストの読み取り、チャレンジへの署名の確認、
  GitHub でのログインの確認、証明書の組み立て、ログの行、変換したアカウント番号、ルートとその応答、SQL である。
  ネイティブでビルドし、テストする。
- `issuer/worker` (クレート `inka-issuer-worker`) は、それを Cloudflare につなぐ。D1 データベース、`fetch`、
  シークレット、時計である。`worker-build` で `wasm32-unknown-unknown` 向けにビルドする。
- `issuer/migrations` に D1 のテーブルを、`issuer/wrangler.toml` に Worker の設定を置く。
- `issuer/` は独立した Cargo ワークスペースで、`Cargo.lock` も別に持つ。Worker は wasm32 向けにしかビルドできず、
  workers-rs とその wasm-bindgen を連れてくる。ルートのワークスペースのメンバーにすると、それらが inka の
  ロックファイルに入り、inka が配布するものへの `cargo deny` に入り、inka には要るが発行者には要らない 3 つの OS
  でのビルドとテストにも入る。発行者は inka-core と同じ版の `ssh-key` を使い、テストでは inka-core そのものを
  dev-dependency にする。発行者が出した証明書を inka-core がそこで検証し、その下で署名した記録も検証するので、
  両者が気づかれずにずれることはない。ワークフロー `issuer.yaml` がビルド、lint、テストをする。

## API

応答はすべて JSON で、成功したときのステータスは 200 である。エラーは `{"error": <コード>, "message": <文>}` で、
それぞれのステータスを持つ。メッセージは何が誤っていたかを述べ、リクエストの中身は引用しない。応答はキャッシュさせない。

| リクエスト | 応答 |
| --- | --- |
| `POST /challenge` | `{"challenge", "expires_at"}`: 1 回限りの値と、その期限 (Unix 秒)。 |
| `POST /certificate` | `{"certificate"}`: 証明書。コメントのない OpenSSH の 1 行。 |
| `GET /log?after=<seq>&limit=<n>` | `{"rows", "next_after"}`: `after` より後の行を順に `limit` 行まで。 |
| `GET /log/certificate/<hash>` | そのハッシュの証明書の行。なければ 404。 |
| `GET /log/key/<fingerprint>` | `{"rows"}`: そのフィンガープリントの鍵の行を順に。 |
| `GET /issuer-key` | `{"public_key"}`: 発行者がいま署名に使う公開鍵。 |

- チャレンジは 32 バイトの乱数を小文字の 16 進で書いたもの。5 分以内に 1 回だけ使える。
- `POST /certificate` の本文 (16 KiB まで):

  ```json
  {
    "public_key": "ssh-ed25519 AAAA…",
    "challenge": "<POST /challenge の値>",
    "signature": "<sshsig の blob を base64 で>",
    "login": {"provider": "github", "access_token": "<GitHub のデバイスフローで得たもの>"},
    "display_name": "Iwata Taro"
  }
  ```

  `public_key` はデバイスの ed25519 公開鍵。`signature` はその鍵がチャレンジの文字列に、名前空間
  `certificate-request@inka-project.org` で作った sshsig で、記録の `sig` と同じく、バイナリの blob を 1 行の
  base64 で書いたもの。`display_name` は省いてよい。
- 発行者は `POST /certificate` に次の順で答える。どこかで失敗すると、証明書を出さずに終わる。
  1. 本文と、デバイスの鍵を読む。鍵は ed25519 でなければならない。
  2. チャレンジへの署名を確かめる (400 `signature`)。署名が誤っていても、チャレンジは使われずに残る。
  3. チャレンジを取り出し、1 回しか使えないようにする (知らない、使用済み、期限切れのときは 400 `challenge`)。
  4. トークンで GitHub の `GET /user` を呼び、ログイン名、アカウント番号、プロフィール名を得る。GitHub が受け付けない
     トークンは 401 `login_refused`、GitHub が失敗したときは 502 `provider`。
  5. ログイン名が inka のレビュアー名になれるかを確かめる (422 `reviewer_name`)。`con` のような Windows の
     デバイス名はなれない。
  6. 証明書を出し、その行をログに追記し、鍵ごとに変換したアカウント番号を保存して、証明書を返す。
- `GET /log` は `limit` を省くと 100 行、最大 500 行を返す。ページが埋まったときは `next_after` が次のページの
  `after` で、そうでなければ `null` である。`/log/certificate/` のハッシュはログが持つ形のもの。`/log/key/` の
  フィンガープリントは OpenSSH が表示する `SHA256:…` で、その `/` と `+` はパーセントエンコードしてもしなくてもよい。
- Google でのログイン (#470) は `login.provider` の別の値になる。手順 4 より後は同じである。

## 証明書

デバイスの鍵の OpenSSH ユーザー証明書 (`spec.md` の Identity):

- プリンシパルは GitHub のログイン名 1 つだけで、それがレビュアー名になる。
- key id は `github:<アカウント番号>`。
- 拡張 `display-name@inka-project.org` に表示名を入れる。渡されたもの、なければ GitHub のプロフィール名、それもなければ
  ログイン名である。表示名は制御文字を含まない 1 から 100 文字で、前後の空白は落とす。渡されたものがそうでなければ
  断り、プロフィール名がそうでなければ使わない。
- 出した時点から 30 日間有効。
- critical option も、ほかの拡張も持たない。nonce は乱数で、serial は 0。
- 発行者の鍵で署名する。

## 公開ログ

テーブル `log` は出した証明書ごとに 1 行を持ち、追記しかしない。行の変更や削除はデータベースが拒む。1 行が持つのは
次のものだけである。

- `seq`: 1 から始まる通し番号。
- `certificate_hash`: バイナリの証明書の SHA-256 を小文字の 16 進で書いたもの。バイナリの証明書とは、OpenSSH の行の
  base64 の欄をデコードしたもので、コメントは含まない。したがって記録の `cert` のハッシュがその証明書のハッシュになる。
- `key_fingerprint`: デバイスの鍵の SHA-256 フィンガープリント `SHA256:<base64>`。
- `date`: 出した日 (UTC) `YYYY-MM-DD`。
- `previous_hash`: 1 つ前の行のハッシュ。最初の行では 0 が 64 個。

行のハッシュは、5 つの欄をこの順に並べ、それぞれの後に改行を付け、数は 10 進で書いたものの SHA-256 を、小文字の
16 進で書いたものである。

```text
<seq>\n<certificate_hash>\n<key_fingerprint>\n<date>\n<previous_hash>\n
```

そのため、行を変えたり消したりすると次の行で鎖が切れ、ログの写しを持つ人なら誰でも気づける。ログには
アカウントを指すものは何もない。アカウント番号、ログイン名、表示名、メールアドレス、プロバイダのどれも入らない。

## 保存するもの、しないもの

D1 データベースのテーブルは 3 つで、発行者はほかに何も保存しない。

- `challenges`: 渡してまだ使われていないチャレンジと、その期限。使われると消し、期限の切れたものは次にチャレンジを
  渡すときにまとめて消す。
- `log`: 公開ログ。
- `accounts`: 鍵のフィンガープリントごとに、その鍵を証明したアカウントを変換したもの。`github:<アカウント番号>` の、
  シークレット `ACCOUNT_HMAC_KEY` による HMAC-SHA256 を小文字の 16 進で書いたもの。2 つのアカウントで証明された
  鍵は 2 行を持つ。デバイスをなくした人が後で自分のアカウントの鍵を探して止められるように残す。公開はしない。

発行者は、アクセストークン、ログイン名、アカウント番号、名前、表示名、メールアドレス、IP アドレス、証明書のどれも
保存せず、ログにも書かない。Worker はログを 1 行も書かず、`wrangler.toml` で Workers Logs と Logpush を切っている。
Cloudflare 自身は接続を運ぶネットワークとしてそれを見るが、発行者はそこから何も残さない。

テスト (`issuer/core/tests/issue.rs`) は同じ SQL を SQLite で動かして証明書を出し、すべてのテーブルを読んで、
これらの値しかないことを確かめる。

## 鍵

Worker は 2 つのシークレットを持つ。

- `ISSUER_KEY`: 証明書に署名する ed25519 の秘密鍵。`openssl genpkey -algorithm ed25519` が書く PKCS #8 PEM。
- `ACCOUNT_HMAC_KEY`: 32 バイトの乱数の base64。`openssl rand -base64 32` が書くもの。

どちらも、`main` で手で起動するワークフロー `issuer-keys.yaml` が環境 `issuer` で作る。

- 各シークレットはランナーの上でシェル変数の中に作り、そのまま `wrangler secret put` に渡す。シークレットは
  ファイルにもログにも書かない。
- ジョブサマリーに出すのは、発行者の鍵の公開鍵とそのフィンガープリントだけである。
- その公開鍵をプルリクエストで `crate/inka-core/issuer-keys` に加え、inka のリリースがそれを信頼する。

発行者の鍵を取り替えるときも、同じワークフローを `secret: issuer-key` で使う。Worker はすぐ新しい鍵で署名するので、
その鍵を含む inka がリリースされるまで、手元の inka は発行者が出した証明書を信頼しない。古い公開鍵は `issuer-keys`
に残しておく。その下で証明された記録は検証できたままになる。Worker がどの鍵で署名しているかは `GET /issuer-key`
でわかる。アカウントの鍵は 1 度だけ作る。新しくすると、すでに証明した鍵のアカウントを探せなくなる。

Worker のデプロイは、同じく `main` で手で起動し、環境 `issuer` で動くワークフロー `issuer-deploy.yaml` がする。
まだ適用していない D1 のマイグレーションを適用し、そのコミットからビルドした Worker をデプロイする。inka を
リリースしても発行者はデプロイされない。

## 発行者を変えられる人

発行者の秘密鍵を使えるのは発行者の関数だけである。鍵は Worker のシークレットで、Cloudflare はそれを Worker にしか
渡さず、入れたメンテナにも見せない。関数やその設定を変えられるのは、inka をリリースできる人である。

- コードは、保護された `main` へのプルリクエストでしか変えられない。
- 鍵とデプロイは `issuer-keys.yaml` と `issuer-deploy.yaml` を通り、これらは環境 `issuer` でしか動かない。その環境の
  必須レビュアーは inka をリリースできる人で、Cloudflare の API トークンを持つのはその環境だけである。
- Worker を動かす Cloudflare アカウントのメンバーは、inka をリリースできる人だけである。

その全員が、GitHub (組織の設定で必須にする) でも Cloudflare (アカウントで必須にする) でも 2段階認証を使う。

## 準備

inka をリリースできるメンテナが、次の順で 1 度だけ行う。

1. **Cloudflare アカウント。** inka をリリースできる人だけが属し、全員が 2段階認証を使うアカウントを使う。
   アカウントの設定で 2段階認証を必須にする。ゾーン `inka-project.org` がなければアカウントに加える。
2. **D1 データベース。** そのアカウントにログインして `npx wrangler d1 create inka-issuer` を実行し、表示された
   `database_id` を、プルリクエストで `issuer/wrangler.toml` のプレースホルダーと置き換える。デプロイの
   ワークフローはプレースホルダーのままでは動かない。
3. **API トークン。** Cloudflare のダッシュボードの My Profile → API Tokens で、そのアカウントだけに対するトークンを
   作る。権限は *Workers Scripts: Edit*、*D1: Edit* と、ゾーン `inka-project.org` に対する *Workers Routes: Edit*
   と *DNS: Edit* (カスタムドメインは自分の DNS レコードを作る) で、ほかの権限は与えない。
4. **GitHub の環境。** Settings → Environments で `issuer` を作る。必須レビュアーに inka をリリースできる人を加え、
   2 人以上になったら *Prevent self-review* を有効にし、デプロイできるブランチを `main` に限る。トークンを環境の
   シークレット `CLOUDFLARE_API_TOKEN` に、Cloudflare のアカウント ID を環境の変数 `CLOUDFLARE_ACCOUNT_ID` に入れる。
5. **デプロイ。** `issuer-deploy.yaml` を実行する。テーブルと、`issuer.inka-project.org` の Worker ができる
   (`wrangler.toml` のルートがカスタムドメインを作る)。
6. **鍵。** `issuer-keys.yaml` を `secret: both` で実行する。サマリーの公開鍵をプルリクエストで
   `crate/inka-core/issuer-keys` に加え、`GET /issuer-key` が同じ鍵を返すことを確かめる。
7. **GitHub の OAuth App。** 組織の Settings → Developer settings → OAuth Apps で、ホームページ
   `https://github.com/ut-issl/inka` の app *inka* を作る。コールバック URL は何でもよい (デバイスフローは使わない)。
   *Enable Device Flow* を有効にする。client id は公開してよく、inka に組み込む (#438)。client secret は要らないので
   作らない。app はスコープを求めない。`GET /user` にスコープは要らない。
