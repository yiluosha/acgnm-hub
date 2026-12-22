import { clear, loadError } from './util.js';
import { bus } from './api.js';

const routes = new Map();
const stack = [];
let current = null;
let token = 0;

export const router = {
  register(name, render) { routes.set(name, render); },
  get current() { return current; },
  async go(name, params = {}, { replace = false } = {}) {
    const view = document.getElementById('view');
    if (current && !replace) stack.push({ ...current, scroll: view.scrollTop });
    current = { name, params };
    await render(0);
  },
  async back() {
    const prev = stack.pop();
    if (!prev) return;
    current = { name: prev.name, params: prev.params };
    await render(prev.scroll || 0);
  },
  async refresh() {
    if (current) await render(document.getElementById('view').scrollTop, true);
  },
  canGoBack: () => stack.length > 0,
};

async function render(scroll, keep = false) {
  const view = document.getElementById('view');
  const my = ++token;
  const fn = routes.get(current.name);
  const page = document.createElement('div');
  page.className = 'page';
  if (keep) page.style.animation = 'none';
  // The old page stays until the new one is ready; a slow one gets a bar at the top.
  const slow = setTimeout(() => { if (my === token) view.classList.add('loading'); }, 200);
  try {
    await fn(page, current.params);
  } catch (e) {
    console.error(e);
    page.replaceChildren(loadError(e, () => router.refresh()));
  }
  clearTimeout(slow);
  if (my !== token) return; // a newer navigation won
  view.classList.remove('loading');
  clear(view).append(page);
  view.scrollTop = scroll;
  bus.emit('route', current);
}
