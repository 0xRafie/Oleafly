/** True in a window opened with Open in New Window. Updates and similar one-per-app work belong to the first window. */
export function inExtraWindow(): boolean {
  return (globalThis as { __OLEAFLY_EXTRA_WINDOW__?: boolean }).__OLEAFLY_EXTRA_WINDOW__ === true;
}
