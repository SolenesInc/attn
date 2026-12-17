import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { classify } from './perfMeasure.mjs';

const app = '/Users/a/Applications/attn-perf.app/Contents';
const helper = `${app}/Frameworks/attn-app Helper.app/Contents/MacOS/attn-app Helper`;
const renderer = `${app}/Frameworks/attn-app Helper (Renderer).app/Contents/MacOS/attn-app Helper (Renderer)`;

describe('perf process classes', () => {
  it('counts each process under the class of what it does for attn', () => {
    for (const [command, expected] of [
      [`${app}/MacOS/attn-app`, 'app'],
      [`${app}/MacOS/attn-app --flag`, 'app'],
      [`${helper} --type=gpu-process --gpu-recent-crash-count=0`, 'chromium_gpu'],
      [`${helper} --type=utility --utility-sub-type=network.mojom.NetworkService --lang=en-US`, 'chromium_network'],
      [`${helper} --type=utility --utility-sub-type=storage.mojom.StorageService`, 'chromium_storage'],
      [`${helper} --type=utility --utility-sub-type=audio.mojom.AudioService`, 'chromium_utility'],
      [`${renderer} --type=renderer --lang=en-US`, 'chromium_renderer'],
      ['/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent', 'webkit_webcontent'],
      ['/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU', 'webkit_gpu'],
      [`${app}/MacOS/attn daemon`, 'daemon'],
      [`${app}/MacOS/attn-pty-host --socket x`, 'pty_host'],
      ['/bin/zsh -l', 'shell'],
    ]) {
      assert.equal(classify({ command, comm: 'other' }), expected, command);
    }
  });
});
