import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

test('the first proposal gets the requested revision without the grading questions', t => {
  const cwd = mkdtempSync(join(tmpdir(), 'proposal-eval-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const run = (cmd, ...args) => execFileSync(cmd, args, { cwd, encoding: 'utf8' }).trim();
  const cli = 'scripts/workflow-eval/proposals.mjs';
  const sources = join(cwd, 'internal/prompts/content/skills/attn-workflow/references');
  mkdirSync(sources, { recursive: true });
  mkdirSync(join(cwd, 'scripts/workflow-eval'), { recursive: true });
  copyFileSync(new URL('./proposals.mjs', import.meta.url), join(cwd, cli));
  run('git', 'init', '-q');
  const revisions = ['original', 'revised'].map(version => {
    for (const id of ['discuss', 'align', 'review']) {
      writeFileSync(join(sources, id + '.md'), version + '-' + id);
    }
    run('git', 'add', 'internal');
    return [version, run('git', 'write-tree')];
  });

  for (const [name, references] of [['worktrees', ['discuss', 'align']], ['exports', ['review']]]) {
    const rubric = run(process.execPath, cli, 'rubric', name);
    const questions = rubric.match(/[^.?!\n]+\?/g) ?? [];
    assert.ok(questions.length > 0);
    for (const [version, ref] of revisions) {
      const draft = run(process.execPath, cli, 'draft', name, ref);
      for (const id of references) assert.ok(draft.includes(version + '-' + id), name + ' missing ' + version + '-' + id);
      for (const question of questions) {
        assert.ok(!draft.includes(question.replace(/^- /, '').trim()), name + ' leaked a grading question');
      }
    }
  }
});
