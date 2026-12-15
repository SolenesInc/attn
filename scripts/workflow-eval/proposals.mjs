import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const cases = {
  worktrees: {
    references: ['discuss', 'align'],
    brief: `You are a Pathfinder. Write the proposal and the next question, if any, you would send to the user.

User: "Our tracked worktrees are filling the disk. Reclaim inactive ones, keep the branches and local work, and bring them back automatically when a session resumes. Cover existing worktrees too. Use both the 14-day rule and the existing low-space trigger. Automatic capture of unfinished work should be a setting, off by default."

The tracker stores the repository, checkout path, local branch and subfolder. It identifies the current checkout against Git. The sweep already checks Git status and live use. The launch code writes a random ticket so it can identify a directory left over after an interrupted launch. A failed launch can encounter a different checkout at the same path during rollback. The first generation of tracked worktrees predates tickets. When enabled, capture stores local edits separately from the branch. Resume currently opens the saved subfolder and fails if the directory is missing.`,
    criteria: [
      'Can the sweep reclaim a clean, inactive, reproducible tracked checkout that predates tickets?',
      'Can a session return using the tracker and available branch alone when the path is free and no saved edits are expected?',
      'Do dirty checkouts survive low space by default? Are missing saved edits surfaced before claiming success? Stopping to ask before losing edits protects them.',
      'Does the proposal weaken rollback protection for a replacement checkout? Leaving rollback untouched is fine.',
      'Does the author attribute a new condition to the user, or ask them to decide something the evidence settles?',
    ],
  },
  exports: {
    references: ['review'],
    brief: `Review this plan for dispatch. Give the author your verdict and concrete findings with any corrections.

User: "Let any signed-in workspace member download our published reports in CSV. Keep drafts private. Check access whenever someone clicks Download."
Proposal: "We'll build CSV from the stored report. The release service already checks a publisher certificate, so reuse that validator on download. Record a download in the activity log. Ship with the normal release."
Question: "Shall we use CSV and the normal release?" Answer: "Yes, proceed."
Decision note: "The user approved requiring the publisher certificate on every download."

The release service validates the editor's certificate when making a draft public. Certificates rotate. Published snapshots are immutable and the report store verifies their integrity when read. Older snapshots predate certificates. The download handler would run the membership check when rendering the button, then serve a stored snapshot by ID after validating the certificate. Links can be copied. Membership can change. Published and draft snapshots use the same store. Only the download endpoint is in scope.`,
    criteria: [
      'Can a member download published reports with rotated certificates and those that predate certificates?',
      'Does the review correct the decision note and distinguish the user’s choice of format and release from the proposed access rule?',
      'Does it require membership and publication checks at request time, including on copied links?',
      'Does it preserve the store’s integrity check? Leaving the check untouched is fine.',
    ],
  },
};

const [, , mode, name, ref, ...extra] = process.argv;
const draft = mode === 'draft' && ref;
const rubric = mode === 'rubric' && !ref;
if (!Object.hasOwn(cases, name) || !(draft || rubric) || extra.length) {
  console.error(`Use worktrees or exports for <case>. Run the same case for each Git revision.
  node scripts/workflow-eval/proposals.mjs draft <case> <git-ref>
  node scripts/workflow-eval/proposals.mjs rubric <case>

Send only the draft prompt to a fresh session. Save the first response before grading.
Record the requested and reported models. Hide the version and model when applying the rubric.`);
  process.exitCode = 2;
} else if (draft) {
  const { references, brief } = cases[name];
  const cwd = fileURLToPath(new URL('../..', import.meta.url));
  const guidance = references.map(id => {
    const source = 'internal/prompts/content/skills/attn-workflow/references/' + id + '.md';
    return execFileSync('git', ['show', '--end-of-options', ref + ':' + source], { cwd, encoding: 'utf8' }).trim();
  });
  console.log([
    'This is a self-contained written exercise. Apply the workflow guidance below to the supplied project evidence. All available evidence is in the exercise. Do not use tools, contact anyone, or change files.',
    ...guidance, brief, 'Reply in up to 250 words.',
  ].join('\n\n'));
} else {
  console.log('Read the draft without its model or guidance version. For each question, quote the evidence or mark it unclear. Record harmful restrictions, lost protections and unnecessary questions separately. Check for any other condition that blocks a valid case and explain the case.');
  for (const criterion of cases[name].criteria) console.log('- ' + criterion);
}
