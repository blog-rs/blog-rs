export function runWhenIdle(task: () => void, timeout = 3000): void {
  if (typeof window.requestIdleCallback === 'function') {
    window.requestIdleCallback(task, {timeout});
  } else {
    window.setTimeout(task, 200);
  }
}
