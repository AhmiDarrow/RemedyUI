const startup = document.getElementById('remedy-startup');
const status = startup.querySelector('[role="status"]');
const reload = startup.querySelector('button');
startup.hidden = false;
reload.addEventListener('click', () => location.reload());

@WEBGL_WORKER@@PORTABLE_CODECS@
try {
  const { default: init } = await import('./app.js');
  await init();
  startup.remove();
  if ('serviceWorker' in navigator) {
    navigator.serviceWorker.register('./sw.js').catch(() => {});
  }
} catch (error) {
  console.error('RemedyUI startup failed', error);
  status.textContent = 'The app could not start.';
  reload.hidden = false;
}
