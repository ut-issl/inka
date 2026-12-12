# review-loop: the review of format 2, run once

A small argument whose records were made by running the review loop on it with `inka`.
The project was written and checked, then reviewed. It was held and released, argued against and answered,
edited, and had a held node removed.
Every record under `records/` is one that a step below wrote.

Japanese version: [README_ja.md](README_ja.md)

## The argument

`argument/mission.inka` holds one objective, `mission`, which rests on `power` and `link`.

- `power` rests on `array` and `battery`, and is argued against by `shading`. `attitude_rule` answers `shading`.
- `link` rests on `margin` and is argued against by `pointing_doubt`. Nothing answers `pointing_doubt`.

`shading` and `pointing_doubt` are on the con side; every other node is on the pro side.

## The loop

1. **Write and check.**
   The argument is written, and `inka check` asks for its three defeaters to be registered.
2. **Register.**
   A session of `inka review --as alice` starts, and places a hold on each defeater: `shading`, `attitude_rule`
   and `pointing_doubt`. The check now passes.
3. **Review.**
   alice releases the hold on the answer, `attitude_rule`, and accepts it with a comment, since it is her second
   record on it. She accepts `array`, `battery`, `margin` and the ground station, `ground`.
4. **Hold.**
   bob holds `margin` (the margin is computed for clear weather only).
   carol holds `ground` (the 34 m antenna is not booked yet).
5. **Answer.**
   alice releases the hold on `shading`, marks it resolved, and accepts `power`.
   `shading` is now defeated: it is resolved, nothing holds it, and its answer is established.
6. **Edit.**
   The text of `margin` is reworded. bob's hold stays in force: an edit does not end a hold.
7. **Remove.**
   `ground` is taken out of the argument. carol's hold moves to `link`, the node that listed it, and is now a hold
   without a target.

## What `inka eval` says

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

The defeated defeater, `shading`, and its answer are in a good state, and so is `power`.
`pointing_doubt` stands: it lists nothing that could defeat it, and it stops `link`.
`margin` keeps bob's hold through the edit, and `link` carries carol's hold from the removed `ground`.
The command exits non-zero, since the argument does not pass.

A rename of a node that leaves its text alone loses none of its acceptances, and the removal of another held
node moves its hold too. `crate/inka-cli/tests/review_loop.rs` checks both on a copy of this project.
