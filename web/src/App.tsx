/**
 * The application shell: one page from the server, two surfaces over it,
 * and the page of the policy.
 *
 * The review surface walks the review queue one local view at a time; the
 * graph surface shows the whole argument as cards, explored from its roots. Both read the same page, so they
 * cannot disagree about what the project says. A project with a policy has a
 * third place, the policy page, where the parts of the policy are reviewed
 * apart from the argument, and an argument that defines terms, figures or
 * tables has a page that lists them with the nodes that refer to each.
 *
 * On a server started without an approver the whole application is read-only.
 * On one that records, a decision appends its records, a defeater is written
 * into the argument, and a record on a part of the policy stores the version
 * of the policy beside the records. Nothing here edits text that is already
 * in the argument, the values, the evidence, or an existing record.
 */

import { useEffect, useMemo, useState } from 'react'
import { HashRouter, NavLink, Route, Routes } from 'react-router'

import { FigureGate } from './components/Figure'
import { type PageItems, PageItemsContext } from './components/ItemReference'
import { PAGE_URL, SESSION_URL } from './config'
import type { Finding } from './generated/Finding'
import type { ReviewerSession } from './generated/ReviewerSession'
import type { Snapshot } from './generated/Snapshot'
import { GraphSurface } from './graph/GraphSurface'
import { ItemsSurface } from './items/ItemsSurface'
import { pageUrl } from './model/queueChoice'
import { itemsOf } from './model/view'
import { pruneDrafts } from './model/remembered'
import { QueueChoiceContext, useChoiceState } from './hooks/useQueueChoice'
import { Redirect } from './hooks/useRedirect'
import { useSessionState } from './hooks/useSession'
import { usePage } from './hooks/useView'
import { leftOutCount, notFormalLines, person, policyNotFormal } from './model/wording'
import { ITEMS_PATH, POLICY_PATH } from './paths'
import { neutralize } from './text/neutralize'
import { PolicySurface } from './policy/PolicySurface'
import { ReviewSurface } from './review/ReviewSurface'

export function App() {
  // What the viewer chose for the queue is sent with the request for the
  // page: the core narrows and orders it. The first page is the default
  // one, which names the project the remembered choice is read for.
  const [inHand, setInHand] = useState<Snapshot | undefined>(undefined)
  const choosing = useChoiceState(inHand)
  const { state, reload, readFailure, startFailure, failedReads } = usePage(pageUrl(PAGE_URL, choosing.choice))
  useEffect(() => {
    if (state.status === 'ready') setInHand(state.snapshot)
  }, [state])
  const { reviewer, known: sessionKnown, recordsNothing } = useSessionState(SESSION_URL, state)
  // A draft comment is offered only under the content it was written for:
  // every page read forgets those whose target reads otherwise now.
  useEffect(() => {
    if (state.status === 'ready') pruneDrafts(state.snapshot.project, state.view.nodes)
  }, [state])

  // Every item of the page, for the references that lead to one and the
  // images read for the page in hand.
  const snapshotNow = state.status === 'ready' ? state.snapshot : null
  const pageItems = useMemo<PageItems>(
    () => ({
      page: snapshotNow,
      items: new Map((snapshotNow === null ? [] : itemsOf(snapshotNow)).map((item) => [item.id, item])),
    }),
    [snapshotNow],
  )

  if (state.status === 'loading') {
    return <p className="notice">Loading the argument…</p>
  }
  if (state.status === 'error') {
    return (
      <div className="notice notice--error" role="alert">
        <p>Could not load the argument.</p>
        <pre>{state.message}</pre>
      </div>
    )
  }
  if (state.status === 'rejected') {
    return <Findings findings={state.findings} />
  }
  const notFormal = policyNotFormal(state.snapshot)
  // The hash carries the route, so the bundle works wherever it is mounted
  // and the server needs to know nothing about the surfaces.
  return (
    <QueueChoiceContext.Provider value={choosing}>
      <HashRouter>
        <div className={`shell${readFailure === null ? '' : ' shell--stale'}`}>
          <Masthead snapshot={state.snapshot} reviewer={reviewer} sessionKnown={sessionKnown} />
          {/* A page is kept when it cannot be read again. */}
          {readFailure === null ? null : (
            <p className="notice notice--stale" role="alert">
              The page could not be read again: {readFailure.replace(/\.$/, '')}. It is read again when the window comes
              back.
            </p>
          )}
          {/* The page is fresh, but the session that records on it did not start. */}
          {startFailure === null ? null : (
            <p className="notice notice--stale" role="alert">
              The review session did not start: {startFailure.replace(/\.$/, '')}. It is started again when the page is
              read again.
            </p>
          )}
          {/* The server records, and not from this page: its core is of another version of inka. */}
          {recordsNothing === null ? null : (
            <p className="notice notice--stale" role="status" aria-label="This page records nothing">
              Nothing is recorded from this page: {recordsNothing.replace(/\.$/, '')}.
            </p>
          )}
          {/* Every verdict below is computed with a policy that is not accepted: what it lacks is said above them. */}
          {notFormal === null ? null : (
            <div className="notice notice--policy" role="status" aria-label="The policy is not accepted">
              <pre>{neutralize(notFormalLines(notFormal).join('\n'))}</pre>
            </div>
          )}
          <PageItemsContext.Provider value={pageItems}>
          {/* The images of the figures on screen say whether they are shown: a target waits for its own. */}
          <FigureGate>
          {/* Another project at the same address starts from its own remembered state. */}
          <Routes key={state.snapshot.project ?? ''}>
            {['/review/hold/:hold', '/review/:id?'].map((path) => (
              <Route
                key={path}
                path={path}
                element={
                  <ReviewSurface
                    snapshot={state.snapshot}
                    nodes={state.view.nodes}
                    reviewer={reviewer}
                    onReload={reload}
                    failedReads={failedReads}
                    sessionKnown={sessionKnown}
                  />
                }
              />
            ))}
            <Route
              path="/graph/:id?"
              element={
                <GraphSurface
                  snapshot={state.snapshot}
                  nodes={state.view.nodes}
                  reviewer={reviewer}
                  onReload={reload}
                  failedReads={failedReads}
                />
              }
            />
            {/* The parts of the policy are reviewed on a page of their own, apart from the argument. */}
            <Route
              path={POLICY_PATH}
              element={<PolicySurface snapshot={state.snapshot} reviewer={reviewer} onReload={reload} />}
            />
            {/* Every term, figure and table, with the nodes that refer to each. */}
            <Route
              path={`${ITEMS_PATH}/:id?`}
              element={<ItemsSurface snapshot={state.snapshot} nodes={state.view.nodes} />}
            />
            <Route path="*" element={<Redirect to="/review" />} />
          </Routes>
          </FigureGate>
          </PageItemsContext.Provider>
        </div>
      </HashRouter>
    </QueueChoiceContext.Provider>
  )
}

/**
 * The surfaces, who decisions are recorded as, and the count `inka eval`
 * prints — always in sight.
 */
function Masthead({
  snapshot,
  reviewer,
  sessionKnown,
}: {
  snapshot: Snapshot
  reviewer: ReviewerSession | null
  sessionKnown: boolean
}) {
  // A page says who records only once the server has said it.
  const unsaid = !sessionKnown
  return (
    // The masthead is laid out for a narrow screen too.
    <header className="masthead">
      <span className="masthead__name">inka</span>
      <nav className="masthead__surfaces" aria-label="Surfaces">
        <NavLink to="/review" className="masthead__surface">
          Review
        </NavLink>
        <NavLink to="/graph" className="masthead__surface">
          Graph
        </NavLink>
        {/* Only an argument that defines a term, a figure or a table has a page of them. */}
        {itemsOf(snapshot).length === 0 ? null : (
          <NavLink to={ITEMS_PATH} className="masthead__surface">
            Items
          </NavLink>
        )}
        {/* Only a project with a policy has parts to review. */}
        {snapshot.policy_version === undefined ? null : (
          <NavLink to={POLICY_PATH} className="masthead__surface">
            Policy
          </NavLink>
        )}
      </nav>
      <span className="masthead__reviewer">
        {reviewer ? (
          <>
            recording as <strong>{neutralize(person(reviewer.approver, reviewer.display_name))}</strong>
          </>
        ) : unsaid ? null : (
          'read-only'
        )}
      </span>
      <span className="masthead__count">
        established {snapshot.established}/{snapshot.total}
        {/* Every node carries its status, but the argument does not pass while such a hold stands. */}
        {snapshot.failing_holds.length > 0 ? ' · the argument does not pass' : null}
        {/* Nor does it under a policy that is not formal, whatever its nodes say. */}
        {policyNotFormal(snapshot) !== null ? ' · the policy is not accepted' : null}
        {/* Leaving records out only reduces what counts: how many is said beside the count, each on its node. */}
        {snapshot.left_out.length > 0 ? ` · ${leftOutCount(snapshot.left_out.length)}` : null}
      </span>
    </header>
  )
}

/**
 * A project that does not check, as the findings `inka check` reports. There
 * is no argument to draw until they are fixed; reloading the page asks again.
 */
function Findings({ findings }: { findings: readonly Finding[] }) {
  return (
    <div className="notice notice--error" role="alert">
      <p>The project does not check, so there is no argument to show.</p>
      <ul className="findings">
        {findings.map((finding, index) => (
          <li key={index} className={`findings__item findings__item--${finding.severity}`}>
            <span className="findings__severity">{finding.severity}</span>
            {finding.location ? (
              <code className="findings__location">
                {finding.location.path}:{finding.location.line}:{finding.location.column}
              </code>
            ) : null}
            <span className="findings__message">{finding.message}</span>
          </li>
        ))}
      </ul>
    </div>
  )
}
