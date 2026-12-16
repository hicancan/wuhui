// An edition is the exact set of files in this document, not the native release number.
export function watchUpdates(onReady: (untouched: boolean) => void) {
  const edition = document.documentElement.dataset.edition;
  if (!edition || !('serviceWorker' in navigator)) return;
  const workers = navigator.serviceWorker;
  let untouched = true;
  const interact = () => {
    untouched = false;
  };
  const events = ['pointerdown', 'keydown', 'click', 'input', 'hashchange'];
  for (const type of events) window.addEventListener(type, interact, { capture: true, once: true });

  const identify = () => workers.controller?.postMessage({ edition });
  const receive = (event: MessageEvent) => {
    if (event.source !== workers.controller || typeof event.data?.edition !== 'string') return;
    if (event.data.edition !== edition) onReady(untouched);
  };
  const check = async () => {
    if (document.hidden || !workers.controller) return;
    identify();
    try {
      const registration = await workers.getRegistration();
      if (registration && !registration.installing) await registration.update();
    } catch {
      // The installed board stays usable during an outage. Retry on reconnect or return.
    }
  };
  workers.addEventListener('message', receive);
  workers.addEventListener('controllerchange', identify);
  document.addEventListener('visibilitychange', check);
  window.addEventListener('online', check);
  const restore = (event: PageTransitionEvent) => {
    if (event.persisted) void check();
  };
  window.addEventListener('pageshow', restore);
  const timer = window.setInterval(check, 5 * 60_000);
  // Controlled navigations already trigger a browser update check. Also cover
  // a worker which finished activating before this document's script ran.
  identify();
  return () => {
    clearInterval(timer);
    for (const type of events) window.removeEventListener(type, interact, true);
    workers.removeEventListener('message', receive);
    workers.removeEventListener('controllerchange', identify);
    document.removeEventListener('visibilitychange', check);
    window.removeEventListener('online', check);
    window.removeEventListener('pageshow', restore);
  };
}
