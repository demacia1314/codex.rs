function applyTheme(mode) {
  const light = mode === 'light';
  document.documentElement.dataset.theme = light ? 'light' : 'dark';
  document.querySelector('meta[name="theme-color"]').content = light ? '#f4f6fa' : '#050608';
}
try {
  applyTheme(localStorage.getItem('theme'));
} catch { applyTheme('dark'); }
