const $ = (id) => document.getElementById(id);

async function activeTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

function showRunning(p) {
  $('choices').hidden = true;
  $('running').hidden = false;
  if (p) {
    $('phase').textContent = p.message || 'Capturing…';
    $('bar').max = Math.max(1, p.total);
    $('bar').value = p.done;
  }
}

function showError(text) {
  $('error').textContent = text;
  $('error').hidden = !text;
}

chrome.runtime.onMessage.addListener((msg) => {
  if (msg.type === 'progress') showRunning(msg.progress);
  if (msg.type === 'finished') window.close();
});

for (const b of document.querySelectorAll('.choice[data-mode]')) {
  b.addEventListener('click', async () => {
    showError('');
    const tab = await activeTab();
    const mode = b.dataset.mode;
    if (mode === 'full') showRunning({ message: 'Preparing the page…', done: 0, total: 1 });
    // A region is picked on the page itself: close the popup so the page can take the pointer.
    const pending = chrome.runtime.sendMessage({ type: 'start', mode, tabId: tab.id });
    if (mode === 'region') window.close();
    const r = await pending;
    if (r && !r.ok && !r.cancelled) {
      $('choices').hidden = false;
      $('running').hidden = true;
      showError(r.error || 'The capture failed.');
    }
  });
}

$('print').addEventListener('click', async () => {
  const tab = await activeTab();
  const r = await chrome.runtime.sendMessage({ type: 'print', tabId: tab.id });
  if (r && !r.ok) showError(r.error);
  else window.close();
});

$('cancel').addEventListener('click', () => chrome.runtime.sendMessage({ type: 'cancel' }));

chrome.runtime.sendMessage({ type: 'status' }).then((s) => {
  if (s?.running) showRunning(s.progress);
});
