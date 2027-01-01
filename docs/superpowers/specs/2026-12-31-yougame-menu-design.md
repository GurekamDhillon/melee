# YouGame main-menu tab

Add a shoulder-accessible YouGame tab alongside Melee.rs when the YouGame desktop bridge is available. Use the existing menu plates, navigation and online character select. Canceling a search or leaving a session returns to the selected YouGame row.

## First release

| Row | What it opens |
| --- | --- |
| Unranked | YouGame-only 1v1 casual matchmaking, with rematches in the same room |
| Ranked | YouGame-only 1v1 best of three, with a separate YouGame rating |
| Friends | Private two-player YouGame lobby, with invitations and rematches |

Keep the existing Online routes, including blended Unranked and the local Ladder. Reuse the existing invite-launch path so an accepted YouGame invite joins the private room directly. The tab should require no Slippi login. Use the existing search and connection status UI, including cancel and retry.

## Matchmaking and results

Carry the requested YouGame queue explicitly from the tab through the online host into the desktop ticket and room search. The existing YouGame Unranked pool and compatibility behavior should continue to serve casual matchmaking. Keep private rooms out of public searches.

Expose Ranked once the native listing and bridge support rated singles. Confirm the granted queue before entering a ranked set. If the service grants casual matchmaking or requires sign-in, show that status and return to the tab. Reuse the engine's existing set flow where practical. The room keeper records each confirmed game under a distinct ID and completes the match once at two wins. Use YouGame's acknowledged result for rating status, and verify the disconnect and abandoned-set behavior against the room protocol before enabling Ranked.

## Acceptance

Check that standalone launches have no YouGame tab and that a YouGame launch can open the tab, cancel each search and retry. Verify the three routes with two identities in a private staging environment. Cover casual rematches, a Friends invitation from outside the game, ranked queue refusal, and a ranked set that records each game and completes exactly once. Check the existing Online routes for regressions.

## Later modes

Doubles and three- or four-player free-for-all require multi-peer rollback, seat ownership and a four-player online character select. Expose those modes when they can be played end to end. Revisit Tournaments once the native cup flow is available and tested.
