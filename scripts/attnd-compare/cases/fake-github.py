#!/usr/bin/env python3
"""Stands in for gh and for the GitHub behind it: put it on PATH as gh. It never opens a connection.

$ROOT/looks.json, beside the folder that holds this program, is a list of what a wait sees, one look after another. The last
one stays. A look is an object of:
  pr           fields of the pull request that replace those of a green one
  comments, reviews, threads
               the nodes of the feedback
  missing      "readiness" or "feedback": that request finds no pull request
  fail         "readiness" or "feedback": that request ends with the text in "words"
  answer       "readiness" or "feedback": that request answers with the text in "words"
  hang         "readiness" or "feedback": that request never ends
Lists longer than 2 come in pages of 2. Every call is written to $HOME/gh-calls.
"""
import json, os, re, sys, time

root = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0])))
args = sys.argv[1:]
fields = dict(arg.split("=", 1) for arg in args if "=" in arg)
operation = re.search(r"query (\w+)", fields["query"]).group(1)
with open(os.environ["HOME"] + "/gh-calls", "a") as calls:
    shown = [arg if not arg.startswith("query=") else "query " + operation for arg in args]
    print(os.environ.get("GH_REPO"), *shown, file=calls)

counter = root + "/look"
at = int(open(counter).read()) if os.path.exists(counter) else -1
if operation == "PullRequestReadiness":
    at += 1
    open(counter, "w").write(str(at))
looks = json.load(open(root + "/looks.json"))
look = looks[min(at, len(looks) - 1)]

is_feedback = operation in (
    "PullRequestFeedback", "PullRequestReviewBodies", "PullRequestComments", "PullRequestThreads", "PullRequestThreadComments"
)
part = "feedback" if is_feedback else "readiness"
if look.get("hang") == part:
    time.sleep(120)
if look.get("fail") == part:
    print(look["words"], file=sys.stderr)
    sys.exit(1)
if look.get("answer") == part:
    print(look["words"])
    sys.exit(0)


def page(nodes):
    start = int(fields.get("cursor", 0))
    end = start + 2
    return {"nodes": nodes[start:end], "pageInfo": {"hasNextPage": len(nodes) > end, "endCursor": str(end)}}


def first(nodes):
    return {"nodes": nodes[:2], "pageInfo": {"hasNextPage": len(nodes) > 2, "endCursor": "2"}}


threads = look.get("threads", [])
if operation == "PullRequestThreadComments":
    comments = next(thread["comments"] for thread in threads if thread["id"] == fields["id"])
    print(json.dumps({"data": {"node": {"comments": page(comments)}}}))
    sys.exit(0)

number = int(fields["number"])
pr = {
    "number": number, "url": f"https://github.com/{fields['owner']}/{fields['name']}/pull/{number}", "title": "A change",
    "viewerDidAuthor": True, "state": "OPEN", "isDraft": False, "merged": False,
    "headRefOid": "0123456789abcdef0123456789abcdef01234567", "headRefName": "topic", "mergeStateStatus": "CLEAN",
    "reviewDecision": "", "reactions": [], "latestOpinionatedReviews": [], "reviewRequests": [],
    "checks": [{"__typename": "CheckRun", "id": "c1", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS"}],
}
pr.update(look.get("pr", {}))
checks = page(pr.pop("checks"))
pr["commits"] = {"nodes": [{"commit": {"statusCheckRollup": {"contexts": checks}}}]}
pr["reviews"] = look.get("reviews", [])
pr["comments"] = look.get("comments", [])
pr["reviewThreads"] = [dict(thread, comments=first(thread["comments"])) for thread in threads]
for name in ("reactions", "latestOpinionatedReviews", "reviewRequests", "reviews", "comments", "reviewThreads"):
    pr[name] = page(pr[name])
print(json.dumps({"data": {"repository": {"pullRequest": None if look.get("missing") == part else pr}}}))
