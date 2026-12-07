/*
 * Majan panel extension runtime.
 *
 * Runs first in every extension frame (a sandboxed iframe with an opaque
 * origin, no network and no access to the panel). It defines `window.majan`,
 * the only way an extension talks to the panel: every call becomes a
 * postMessage to the parent frame, which checks it against the plugin's
 * declared access before doing anything.
 *
 * Messages are `{majan: 1, type, ...}`. The panel sends `init` once, as a
 * window message from the parent with a MessagePort in `ports[0]`; from then
 * on every message in both directions goes over that port and window
 * messages are ignored. Before `init`, the runtime posts only to the
 * parent's own origin and holds everything else until the port arrives.
 */
(function () {
  'use strict';

  var host = window.parent;
  var port = null;
  var held = [];
  var origin = (function () {
    try {
      return new URL(window.location.href).origin;
    } catch (e) {
      return null;
    }
  })();
  var REQUEST_TIMEOUT_MS = 30000;
  var TONES = { info: true, success: true, error: true };
  var PALETTE = {
    light: {
      '--majan-bg': 'oklch(0.982 0.004 85)',
      '--majan-fg': 'oklch(0.24 0.015 70)',
      '--majan-muted': 'oklch(0.5 0.016 70)',
      '--majan-border': 'oklch(0.905 0.008 80)',
      '--majan-primary': 'oklch(0.5 0.105 168)'
    },
    dark: {
      '--majan-bg': 'oklch(0.175 0.006 70)',
      '--majan-fg': 'oklch(0.94 0.006 85)',
      '--majan-muted': 'oklch(0.7 0.012 80)',
      '--majan-border': 'oklch(0.3 0.008 70)',
      '--majan-primary': 'oklch(0.72 0.12 168)'
    }
  };

  var context = null;
  var readyCallbacks = [];
  var listeners = { value: [], theme: [] };
  var pending = {};
  var sequence = 0;
  var lastHeight = -1;

  function post(message) {
    message.majan = 1;
    if (port) {
      port.postMessage(message);
    } else if (message.type === 'ready') {
      if (origin && origin !== 'null') {
        host.postMessage(message, origin);
      }
    } else {
      // Until the panel hands over its port: kept, the latest size only.
      if (message.type === 'resize') {
        held = held.filter(function (m) {
          return m.type !== 'resize';
        });
      }
      held.push(message);
    }
  }

  function connect(next) {
    port = next;
    port.onmessage = function (event) {
      receive(event.data);
    };
    var queued = held;
    held = [];
    for (var i = 0; i < queued.length; i++) {
      port.postMessage(queued[i]);
    }
  }

  function report(error) {
    if (typeof console !== 'undefined' && console.error) {
      console.error(error);
    }
  }

  function call(fn, arg) {
    try {
      fn(arg);
    } catch (e) {
      report(e);
    }
  }

  function applyTheme(theme, locale, dir) {
    var root = document.documentElement;
    var name = theme === 'dark' ? 'dark' : 'light';
    root.setAttribute('data-theme', name);
    root.setAttribute('lang', locale === 'ar' ? 'ar' : 'en');
    root.setAttribute('dir', dir === 'rtl' ? 'rtl' : 'ltr');
    var colors = PALETTE[name];
    for (var key in colors) {
      root.style.setProperty(key, colors[key]);
    }
    root.style.colorScheme = name;
  }

  function measure() {
    var body = document.body;
    if (!body) {
      return 0;
    }
    var style = window.getComputedStyle(body);
    var margins = (parseFloat(style.marginTop) || 0) + (parseFloat(style.marginBottom) || 0);
    return Math.ceil(body.getBoundingClientRect().height + margins);
  }

  function resize(height) {
    var h = Math.ceil(Number(height));
    if (!isFinite(h) || h < 0) {
      throw new TypeError('majan.resize: height must be a number of pixels');
    }
    if (h !== lastHeight) {
      lastHeight = h;
      post({ type: 'resize', height: h });
    }
  }

  function onInit(next) {
    if (!next || typeof next !== 'object') {
      return;
    }
    context = next;
    applyTheme(context.theme, context.locale, context.dir);
    var callbacks = readyCallbacks;
    readyCallbacks = [];
    for (var i = 0; i < callbacks.length; i++) {
      call(callbacks[i], context);
    }
  }

  function onValue(value) {
    if (context) {
      context.value = value;
    }
    var list = listeners.value.slice();
    for (var i = 0; i < list.length; i++) {
      call(list[i], value);
    }
  }

  function onTheme(data) {
    var theme = { theme: data.theme, locale: data.locale, dir: data.dir };
    if (context) {
      context.theme = data.theme;
      context.locale = data.locale;
      context.dir = data.dir;
    }
    applyTheme(data.theme, data.locale, data.dir);
    var list = listeners.theme.slice();
    for (var i = 0; i < list.length; i++) {
      call(list[i], theme);
    }
  }

  function onResponse(data) {
    var id = data.id;
    if (typeof id !== 'string' || !Object.prototype.hasOwnProperty.call(pending, id)) {
      return;
    }
    var entry = pending[id];
    delete pending[id];
    clearTimeout(entry.timer);
    entry.resolve({ status: data.status, body: data.body });
  }

  // The handshake: the one window message read, and only once.
  window.addEventListener('message', function (event) {
    if (port || event.source !== host || host === window) {
      return;
    }
    var data = event.data;
    if (!data || typeof data !== 'object' || data.majan !== 1 || data.type !== 'init') {
      return;
    }
    var next = event.ports && event.ports[0];
    if (!next) {
      return;
    }
    connect(next);
    onInit(data.context);
  });

  // Everything after init arrives on the port.
  function receive(data) {
    if (!data || typeof data !== 'object' || data.majan !== 1) {
      return;
    }
    switch (data.type) {
      case 'value':
        onValue(data.value);
        break;
      case 'theme':
        onTheme(data);
        break;
      case 'response':
        onResponse(data);
        break;
      default:
        break;
    }
  }

  var majan = {
    ready: function (callback) {
      if (typeof callback !== 'function') {
        throw new TypeError('majan.ready: expected a function');
      }
      if (context) {
        var current = context;
        Promise.resolve().then(function () {
          call(callback, current);
        });
      } else {
        readyCallbacks.push(callback);
      }
    },
    on: function (event, callback) {
      if (!Object.prototype.hasOwnProperty.call(listeners, event)) {
        throw new TypeError("majan.on: unknown event '" + event + "'");
      }
      if (typeof callback !== 'function') {
        throw new TypeError('majan.on: expected a function');
      }
      listeners[event].push(callback);
      return function off() {
        var list = listeners[event];
        var at = list.indexOf(callback);
        if (at >= 0) {
          list.splice(at, 1);
        }
      };
    },
    setValue: function (value) {
      if (!context || context.kind !== 'interface') {
        throw new Error('majan.setValue: only an interface sets a value');
      }
      context.value = value;
      post({ type: 'set_value', value: value });
    },
    request: function (method, path, options) {
      var opts = options || {};
      return new Promise(function (resolve, reject) {
        if (typeof method !== 'string' || typeof path !== 'string' || path.charAt(0) !== '/') {
          reject(new TypeError('majan.request: expected a method and a path starting with /'));
          return;
        }
        sequence += 1;
        var id = 'r' + sequence + '-' + Date.now().toString(36);
        var message = { type: 'request', id: id, method: method.toUpperCase(), path: path };
        if (opts.query !== undefined) {
          message.query = opts.query;
        }
        if (opts.body !== undefined) {
          message.body = opts.body;
        }
        var timer = setTimeout(function () {
          if (Object.prototype.hasOwnProperty.call(pending, id)) {
            delete pending[id];
            reject(new Error('majan.request: no answer within 30 seconds'));
          }
        }, REQUEST_TIMEOUT_MS);
        pending[id] = { resolve: resolve, timer: timer };
        try {
          post(message);
        } catch (e) {
          delete pending[id];
          clearTimeout(timer);
          reject(e);
        }
      });
    },
    navigate: function (path) {
      post({ type: 'navigate', to: String(path) });
    },
    notify: function (text, tone) {
      post({ type: 'notify', text: String(text), tone: TONES[tone] === true ? tone : 'info' });
    },
    resize: resize
  };

  Object.defineProperty(majan, 'context', {
    enumerable: true,
    get: function () {
      return context;
    }
  });

  Object.defineProperty(window, 'majan', {
    value: Object.freeze(majan),
    writable: false,
    configurable: false,
    enumerable: true
  });

  applyTheme('light', 'en', 'ltr');

  function start() {
    if (typeof ResizeObserver === 'function' && document.body) {
      new ResizeObserver(function () {
        resize(measure());
      }).observe(document.body);
    }
    resize(measure());
    post({ type: 'ready' });
  }

  // Both scripts sit at the end of <body>: wait until the extension's own
  // script has run, so its handlers are in place before init arrives.
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start);
  } else {
    start();
  }
})();
