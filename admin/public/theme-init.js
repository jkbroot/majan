// Applies the saved theme and text direction before the first paint to avoid a flash.
try {
  // Preferences saved before the rename to Majan move to the new keys once.
  ;['theme', 'locale', 'flows.palette'].forEach(function (k) {
    var old = localStorage.getItem('asas.' + k)
    if (old !== null && localStorage.getItem('majan.' + k) === null) localStorage.setItem('majan.' + k, old)
    localStorage.removeItem('asas.' + k)
  })
  var t = localStorage.getItem('majan.theme') || 'system'
  var dark = t === 'dark' || (t === 'system' && matchMedia('(prefers-color-scheme: dark)').matches)
  document.documentElement.classList.toggle('dark', dark)
  var l = localStorage.getItem('majan.locale') || 'ar'
  document.documentElement.lang = l
  document.documentElement.dir = l === 'ar' ? 'rtl' : 'ltr'
} catch (e) {}
