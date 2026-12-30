#!/usr/bin/env bash
# Weekly supply-chain watch: turns the result of a scheduled scan into an issue, because the
# owner follows the issues, not the Actions tab. The scan stayed red three weeks unseen before this.
#
# - failure: opens the alert issue of the workflow, or comments on the one already open;
# - success: closes the alert issue still open, if any;
# - anything else (skipped, cancelled): leaves it as it is.
#
# Inputs (environment): GH_TOKEN and GH_REPO for gh, RESULT (the scan job's result), WORKFLOW (its
# name) and RUN_URL. One issue per workflow, found by its exact title.
set -euo pipefail

title="Weekly scan failed: ${WORKFLOW}"
# A plain listing, not a search: the search index lags by minutes, and an issue opened just before
# would not be found (a second one would be opened). The alert carries the `bug` label.
number=$(TITLE="$title" gh issue list --state open --label bug --limit 500 \
  --json number,title --jq 'map(select(.title == env.TITLE)) | .[0].number // empty')

case "$RESULT" in
  failure)
    if [ -n "$number" ]; then
      gh issue comment "$number" --body "Still failing: ${RUN_URL}"
    else
      gh issue create --title "$title" --label bug --body "The scheduled supply-chain scan (\`cargo audit\`, \`cargo deny\`) failed: ${RUN_URL}

A vulnerability or a new advisory appeared in the RustSec database, or a forbidden licence, source or version entered the graph. Read the failed step, then fix it, or waive it with its reason in \`.cargo/audit.toml\` or \`deny.toml\`. Until then \`package.ps1\` also refuses to build a public release.

This issue closes by itself on the next passing scan. Opened automatically."
    fi
    ;;
  success)
    if [ -n "$number" ]; then
      gh issue close "$number" --comment "The scan passes again: ${RUN_URL}"
    fi
    ;;
  *)
    echo "Scan result '${RESULT}': nothing to report."
    ;;
esac
