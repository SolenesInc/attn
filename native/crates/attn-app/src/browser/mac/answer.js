(() => {
  const handler = window.webkit.messageHandlers.attnArtifactAnswer;
  const post = handler.postMessage.bind(handler);
  const stringify = JSON.stringify;
  const answer = (proposal) => post(stringify(proposal ?? {})).then(() => undefined);
  Object.defineProperty(window, 'attn', { value: Object.freeze({ answer: Object.freeze(answer) }) });
})();
