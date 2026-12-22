# Moving to format 3

Format 3 is now the only format inka reads ([日本語](https://www.space.t.u-tokyo.ac.jp/inka/ja/migrating-to-format-3/)).
A project that names format 2 in its `inka.toml` is refused with this error, and nothing else is read:

```text
format 2 is no longer read: remove the line `format` from [project] in inka.toml, move [phases] to a policy
file, remove the old records under `records/`, and review the argument again with `inka review`; see
https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/
```

This page says what changes, how a project of format 2 moves, what each error means, and what the check against
the git history does with the move.
A project of format 1 starts with [Moving to format 2](migrating-to-format-2.md).

## What changes

- **The whole argument is reviewed again.**
  Format 3 reads no record v2.
  The hash of a node now holds its tags, and a record names the policy it was made under, so a record of format 2
  cannot be carried over.
  The holds are records too, and go with them.
- **The phases move into a policy file.**
  `[phases]` in `inka.toml` is an error.
  The phases are declared in a policy file that the manifest names under `[policy]`, and the policy is reviewed
  as the argument is: it is not formal until its parts are accepted, and the argument is not established while
  its policy is not formal.
- **The `format` key is removed.**
  Every project is of format 3, so `inka.toml` does not say so. `format = 3` is an error as well.

That is why the release is a breaking one: a project of format 2 does not load until it has moved, and its
argument is not established again until its reviewers have accepted it again.

## A project of format 2

Do the steps in this order.
The examples are from a project with the phase `M1` and the reviewer `alice`.

1. **Write down the holds in force.**
   Run `inka eval` with the inka the project has used so far, and keep what it says: the holds are removed with
   the records in step 5, and whoever placed one places it again in step 9.
   Take the list at the commit whose records step 5 removes. When the branch of the move takes in later commits
   of format 2 before it is merged, take it again: a hold placed after the list was written is in no list, and
   nothing in format 3 reads the old records to find it.
2. **Update the version, if the manifest names one.**
   A manifest that names an older release as `[project] inka-version` is refused for that before anything else is
   read: `the project uses inka <old>, and this is inka <new>: …`.
   Set the key to the version of the inka that runs, as `inka --version` prints it.
   A manifest without the key needs no change.
3. **Remove `format`.**
   Delete the line `format = 2` under `[project]` in `inka.toml`. Do not write `format = 3` in its place.
4. **Move the phases to a policy file.**
   Delete the `[phases]` table from `inka.toml`, write its content in a new file, and name the file under
   `[policy]`. For

   ```toml
   [phases]
   order = ["M1", "M2"]
   current = "M1"
   ```

   the file `project.inkapolicy`, beside `inka.toml`, is

   ```text
   phases { M1, M2 }

   current M1
   ```

   and `inka.toml` gets

   ```toml
   [policy]
   file = "project.inkapolicy"
   ```

   The file takes the extension `.inkapolicy`; `project.inkapolicy` is the name `inka init --phases` gives it.
   A project that never used its phases can go without a policy: see
   [A project without phases](#a-project-without-phases).
5. **Remove the old records and stored views.**
   They are every `records/<reviewer>.jsonl` and every file under `records/views/`, which is all a project of
   format 2 has under `records/`:

   ```console
   git rm -r records
   ```

   The git history keeps them: `git show <commit>:records/alice.jsonl` still prints what was recorded.
6. **Add the line for the stored versions of the policy to `.gitattributes`.**
   The `.gitattributes` in the project directory, which `inka init` wrote with two lines, gets a third:

   ```text
   records/*.jsonl -text
   records/views/** -text
   records/policies/** -text
   ```

   Accepting a policy stores its text under `records/policies/`, and git must not convert its line endings.
   A project without the file adds it with the three lines.
7. **Run `inka check`.**
   It passes, or names what is left.
   In a project that lists `defeaters:`, it fails on each of them until step 9, because the holds that registered
   them went with the records:

   ```text
   error: defeater `shading` is not registered: no hold names it; start `inka review` to register it
   ```

8. **Commit the move, and accept the policy.**
   Commit steps 2 to 6 as one commit, with nothing else in it.
   Until another commit follows it, `inka eval` reports the removed records and evaluates nothing:
   [The check against the history](#the-check-against-the-history) says why. `inka review` runs all the same.

   A policy has parts, and each is accepted on its own.
   A policy that only declares phases has three: `phases`, `current`, and `list`, which is the list of the parts.

   ```console
   inka review --policy --as alice --list
   inka review --policy --as alice phases --accept
   inka review --policy --as alice current --accept
   inka review --policy --as alice list --accept
   ```

   Each accept answers with `recorded accept of phases, replacing no version in records/alice.jsonl`.
   After the third, the list says `the policy is accepted: version sha256:… is formal`.
   Without `--list` or a part, `inka review --policy --as alice` walks the parts, and first asks to confirm that
   the policy replaces no version, being the first.
   Commit `records/`.

   While a part is left, `inka eval` and `inka review` say that the policy is not accepted, and name the part.
   With `phases` accepted and committed and the other two not yet, `inka eval` prints:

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

   Once the three parts are accepted, the lines about the policy are gone, and what is left is the argument:

   ```text
   established 0/9
   blame:
     fiat:array: no acceptance covers the current content
     …
   ```

   Later, advancing the phase is an edit of `current` in the policy file, accepted in the same way.
9. **Review the argument again.**
   Start a session, `inka review --as <reviewer>` or `inka serve --as <reviewer>`.
   It first registers the defeaters, after which `inka check` passes:

   ```text
   registered fiat:shading from source: recorded a hold on it in records/alice.jsonl
   ```

   The walk then offers every target, in the order of the review.
   The flags are those of before: `<node> --accept`, `<node> --resolved`, `<node> --hold --comment <text>`.
   Place again the holds written down in step 1 that still apply.

A project that has not moved yet and names its version as `[project] inka-version` keeps working with that version
of inka, which still reads format 2.

## A project without phases

A project of format 2 always had `[phases]`, but one whose argument has no `until:` made no use of them.
Such a project can delete `[phases]` in step 4 and write no `[policy]`. Step 8 is then the commit alone, and the
rest is the same.

A project without a policy is under the built-in rule:

- every target needs one acceptance, from anyone;
- anyone may release a hold, and every hold counts;
- there are no phases, so a record has `"phase": null`, and an `until:` in the argument is an error of
  `inka check`:

  ```text
  `until: M1` names a phase, and the project has none: the phases are declared by `phases` and `current` in
  the policy
  ```

- `inka review --policy` has nothing to review: `the project has no policy: there is no part of a policy to
  record on`.

A policy can be added later, by step 4 and the second half of step 8.

## The errors

Each ends with the address of this page, left out below.

- **`format = 2`** in `inka.toml`: the error at the top of this page.
  Nothing else is read until the line is gone (step 3).
- **`format = 3`** in `inka.toml`:

  ```text
  `format = 3` is not written: format 3 is the only format, so remove the line `format` from [project] in
  inka.toml; …
  ```

  The project may be of format 3 in every other way. Delete the line.
- **`[phases]`** in `inka.toml`:

  ```text
  [phases] is no longer read in inka.toml: write `phases { ... }` and `current ...` in a policy file, name
  the file under `[policy]` as `file = "..."`, remove [phases], and accept the parts of the policy with
  `inka review --policy`: a policy is not formal until its parts are accepted, and the argument is not
  established while its policy is not formal; …
  ```

  This is step 4, followed by step 8.
- **A line of a record v2**, from every command that reads the records:

  ```text
  error: ./records/alice.jsonl:1: malformed record: a record v2 is not read: format 3 reads no record v2, so
  remove the old records and stored views under `records/` and review the argument again with `inka review`; …
  ```

  The line is not damaged: it is a record of format 2.
  Only the first such line is named. Remove the record files and the stored views together (step 5).
- **A stored view of format 2**, from `inka check`, once for each file:

  ```text
  error: ./records/views/2f73…06a3.json: is a stored view of format 2, which only a record v2 names: remove
  it with the old records under `records/`; …
  ```

  A stored view of format 3 says which tags its node had, and this one does not.
  No record that is read refers to it (step 5).

## The check against the history

`inka eval` holds the records against the git history: a record line or a stored view that a parent commit has
and that is gone stops the evaluation.
The commit of the move removes every one of them, and it gets no special case.
So the check fails on that one step, once.

- **In the working tree**, before the move is committed, `inka eval` names each line and each view:

  ```text
  error: ./records/alice.jsonl: line 1 of HEAD is missing from the working tree
  error: ./records/views/2f73…06a3.json: the stored view of HEAD is removed or changed in the working tree
  ```

- **On the commit of the move**, while it is HEAD, the same lines read `of parent commit 413af6c is missing from
  HEAD and from the working tree`.
  `inka check` and `inka review` are not held to the history, and run.
- **On the next commit**, such as the one that adds the acceptances of the policy, `inka eval` runs again: its
  check covers the step from the parents of HEAD to HEAD, and the move is behind it.
- **Over a range**, `inka eval --since <commit>` checks every commit after the one given.
  A range that has the commit of the move in it fails, with `… is missing from commit bab5192` for each line.
  Start the range at the move:

  ```console
  inka eval --since <the commit of the move>
  ```

A CI that runs `inka eval --since <the base of the pull request>` fails on the pull request that makes the move,
whichever way it is merged: the range has the commit of the move, and the merge result lacks what the base has.
Nothing is wrong with that pull request.
Keep it to the move and to what follows from it, have its diff read by a person for that reason, and merge it
with the check failing, as the hosting service lets an administrator do.
Do not take the check out of the CI: every pull request after that one starts at a base that has the move, and
passes as before.

The check stops at the removed lines before it reads anything else, so in that pull request it checks no record
added with the move, and with `--online` asks the issuer about none. Leave the acceptances of the policy and the
new review of the argument to pull requests after the move, which pass the check as usual. Where they are in the
same pull request, run `inka eval --since <the commit of the move>` on its branch, with `--online` when the
records are signed, before it is merged.

If the pull request is merged as one commit, by a squash or as a merge commit, that commit is the move, and
`inka eval` on the branch reports the removed lines until the next commit lands.

## What is new

None of this is needed for the move.

- **Rules by role and tag.** A policy can say whose acceptance a node needs, as in
  `accept structure * #power { require: any(2) and role(power-lead) }`.
- **`only: signed`** leaves out the records that are not signed, and **`id(github:583231)`** names the member of a
  role by an account, which a change of name does not affect. `inka policy accounts` rewrites names as accounts.
- **The policy page** of `inka serve` shows what `inka review --policy` shows, and records what it records.

[Policy language](design/policy-language.md) has all of it.

## See also

- [Policy language](design/policy-language.md): the file, the rules, and how a policy is reviewed.
- [Specification](design/spec.md): the hash, the records, the project layout and the check against the history.
- [Command line](design/cli.md): `inka review --policy`, `inka eval --since` and their output.
- [Moving to format 2](migrating-to-format-2.md): what a project of format 1 changes in its argument first.
