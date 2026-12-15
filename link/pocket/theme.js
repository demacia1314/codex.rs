function applyTheme(mode) {
  const light = mode === 'light';
  document.documentElement.dataset.theme = light ? 'light' : 'dark';
  document.querySelector('meta[name="theme-color"]').content = light ? '#f2f5f8' : '#090c10';
}
try {
  applyTheme(localStorage.getItem('theme'));
} catch { applyTheme('dark'); }
