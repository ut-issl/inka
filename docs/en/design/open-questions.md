# inka — Open Questions

Undecided items, with the current tentative stance and the work that will
settle each. Japanese version: [日本語版](https://www.space.t.u-tokyo.ac.jp/inka/ja/design/open-questions/).

## DSL and semantics

- **Multiset vs. set entries.** No example has wanted the same node twice in a
  `supporters:` or `defeaters:` list. Tentative: a set, with duplicates as an
  error. Revisit only if a real argument needs multiplicity.
- **Values typing and units.** Values accept any TOML value, rendered with its
  TOML spelling (`"0.05 deg (3σ)"`, `42`, `[1.5, 2.0, 3.25]`), so numeric
  parameters and vectors need no quoting. Whether units deserve structure is
  open. Guard: values are for shared literal constants — anything computed or
  verified belongs to an evidence provider, so values must not grow into a
  shadow one.

## Policy

- **Tag vocabulary.** Tags are free vocabulary today. Whether teams may declare
  a closed vocabulary (making unknown tags an error rather than relying on
  selector-side warnings) is open.
- **What `eval-clean` means.** A rule on `current` can require a clean
  evaluation before the phase advances. The version being accepted changes the
  requirements the evaluation applies, so which evaluation counts as clean has
  to be settled without a cycle.

## Evidence

- **bind description vs. statement duplication.** The description (human-side
  contract) tends to restate what the evidence claims. By design both are
  presented at review; recorded as a writing-experience observation to watch.
- **veriq contract-hash scope.** How much of a Python function's context enters
  its contract hash. Settled by the veriq integration.
- **Environment-node granularity.** External libraries are currently imagined
  as a single lockfile-hashed environment node; whether finer granularity is
  needed is open.
- **Closure-hash limits.** Runtime-traced closures reflect executed paths only;
  native extensions are opaque (covered by the environment hash); data files
  read by evidence need explicit inclusion. Start without data-file capture and
  record it as a limitation.
- **graphcal as an input.** Whether [graphcal](https://graphcal.org/docs/) — a
  unit-aware, DAG-based reactive calculation language (`.gcl`) — can be chosen
  as an input to inka is an option under consideration. Nothing is decided:
  neither adoption nor the integration shape (an evidence provider alongside
  `veriq:` / `test:`, a source of shared values, or something else). If inka's
  operating discipline needs capabilities on the graphcal side (e.g. stable
  interface hashes or a machine-readable export), proposing them upstream as
  graphcal PRs is part of the option space.

## Audit and operations

- **Anchoring strength.** A record line removed after it was committed is
  detected against the git history, and finality rests on git and branch
  protection. Whether anything stronger is needed — a transparency log — is a
  reserved extension point, adopted if certification demands it.
- **The form of a certificate.** An OpenSSH certificate is the leading
  option. Also undecided: the spelling of the four `frontend` values, and where
  the issuer's public log lives and how it is read.
- **Login with Google.** Login with GitHub was tried from a terminal and from
  a phone's browser, and the issuer — issuing, the log, stopping a key — is
  built for GitHub. Login with Google from a terminal is built (#470): its
  device flow goes through the issuer, which holds the client secret. It was
  tried with Google itself on 2026-12-15: the certificate names the verified
  email address and `google:<sub>`, and a record signed under it verifies
  offline and passes `inka eval --online`. Stopping a key of a Google account
  is tested against a stand-in only. Login with Google from a phone's browser
  (release 6) has not been tried.
- **Replacing the issuer.** The issuer is the one the inka project runs. A
  project naming an issuer of its own, or GitHub's identity tokens for
  workflows standing in for certificates, are left for later; the certificate
  identifies the issuer's key from the start so that neither changes its form.
  A project running its own set of the application, the login function and
  the GitHub App waits for the same decision, since the login function is the
  issuer.
- **A key that needs a person for each signature.** The `frontend` value of a
  record can be forged by a program that controls the device. A passkey in the browser or a
  FIDO SSH key locally would make each signature need a touch; whether a
  policy can require one, and what that costs a review on a phone, is open.
- **The URL of a branch.** How the Web UI opened directly in a browser is told
  which repository and branch to open is undecided.
- **LLM-lint override UX.** A human override with a logged reason exists as a
  concept; its concrete interface is undecided.
- **Large assumption sets at review time.** How to present a large aggregated
  assumption set in the review UI (grouping, diff-only views) — build the
  naive version first and decide from use.
