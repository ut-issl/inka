# review-loop: 形式 2 のレビューを一度回したもの

小さな論証に `inka` でレビューの流れを一度回し、そのときに作られたレコードを持つプロジェクトである。
書いて検査し、レビューし、hold を置いて解除し、反論を書いてそれに答え、編集し、hold のあるノードを削除した。
`records/` の下のレコードは、どれも以下のいずれかの手順が書いたものである。

English version: [README.md](README.md)

## 論証

`argument/mission.inka` には、`power` と `link` を根拠とする objective `mission` がある。

- `power` は `array` と `battery` を根拠とし、`shading` が反論する。`shading` には `attitude_rule` が答える。
- `link` は `margin` を根拠とし、`pointing_doubt` が反論する。`pointing_doubt` に答えるものはない。

`shading` と `pointing_doubt` は con 側、ほかのノードはすべて pro 側にある。

## 流れ

1. **書いて検査する。**
   論証を書くと、`inka check` は 3 つの defeater の登録を求める。
2. **登録する。**
   `inka review --as alice` のセッションを始めると、それぞれの defeater に hold が置かれる。
   対象は `shading`、`attitude_rule`、`pointing_doubt` である。これで検査が通る。
3. **レビューする。**
   alice は答えである `attitude_rule` の hold を解除し、受け入れる。2 つ目のレコードなので理由を添える。
   `array`、`battery`、`margin` と地上局の `ground` も受け入れる。
4. **hold を置く。**
   bob が `margin` に hold を置く(マージンは晴天時しか計算していない)。
   carol が `ground` に hold を置く(34 m アンテナはまだ予約されていない)。
5. **答える。**
   alice は `shading` の hold を解除して resolved とし、`power` を受け入れる。
   `shading` は defeat された。resolved で、hold がなく、答えが成立しているからである。
6. **編集する。**
   `margin` の文面を書き換える。bob の hold は残る。編集は hold を終わらせない。
7. **削除する。**
   `ground` を論証から外す。carol の hold は、それを挙げていた `link` に移り、対象のない hold になる。

## `inka eval` の出力

```text
established 5/9
blame:
  structure:link: on hold by carol, placed on fiat:ground: the 34 m antenna is not booked yet
  fiat:margin: on hold by bob, placed on fiat:margin: the margin is computed for clear weather only
  objective:mission: no acceptance covers the current content
  fiat:pointing_doubt: on hold by alice, placed on fiat:pointing_doubt: registered from source
  fiat:pointing_doubt: the counterclaim stands: it lists nothing that could defeat it, so it stops the node it hangs from
holds:
  … by alice on fiat:pointing_doubt: registered from source (in force on pointing_doubt)
  … by bob on fiat:margin: the margin is computed for clear weather only (in force on margin)
  … by carol on fiat:ground: the 34 m antenna is not booked yet (hold without a target, in force on link)
```

defeat された `shading` とその答え、そして `power` は良い状態にある。
`pointing_doubt` は成り立っている。defeat されうるものを何も挙げておらず、`link` を止めている。
`margin` には編集を経ても bob の hold が残り、`link` には削除された `ground` から carol の hold が移っている。
論証が通らないので、コマンドは 0 以外で終わる。

文面を変えずにノードの名前を変えても受け入れは失われない。hold のある別のノードを削除すれば、その hold も移る。
この 2 つは、`crate/inka-cli/tests/review_loop.rs` がこのプロジェクトのコピーで確かめる。
