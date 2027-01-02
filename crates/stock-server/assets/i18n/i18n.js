// OpenBizStock 界面语言层（独立模块，低侵入接入）
// 口径与 OpenBizBooks 一致：简体中文原文为真源，词典按原文查译；
// 支持 en / zh-Hans / zh-Hant / fr 四语；选择存 localStorage（obs_ui_lang），
// 缺词回退英文并登记到 window.__i18nMissing 供后台排查，不静默混排。
(function () {
  var KEY = 'obs_ui_lang';
  var SUPPORTED = ['en', 'zh-Hans', 'zh-Hant', 'fr'];
  var LOCALES = { en: 'en-CA', 'zh-Hans': 'zh-CN', 'zh-Hant': 'zh-TW', fr: 'fr-CA' };
  var dicts = {};
  window.__i18nMissing = window.__i18nMissing || [];

  function getLang() {
    try {
      var s = localStorage.getItem(KEY);
      if (SUPPORTED.indexOf(s) >= 0) return s;
    } catch (e) { /* 私密模式 */ }
    var nav = (navigator.language || 'en').toLowerCase();
    if (nav.indexOf('zh-tw') === 0 || nav.indexOf('zh-hk') === 0 || nav.indexOf('zh-hant') === 0) return 'zh-Hant';
    if (nav.indexOf('zh') === 0) return 'zh-Hans';
    if (nav.indexOf('fr') === 0) return 'fr';
    return 'en';
  }
  function setLang(lang) {
    if (SUPPORTED.indexOf(lang) < 0) return;
    try { localStorage.setItem(KEY, lang); } catch (e) {}
    document.documentElement.lang = lang === 'zh-Hans' ? 'zh-Hans' : lang;
    location.reload();
  }
  function load(lang) {
    if (lang === 'zh-Hans') return Promise.resolve();
    return fetch('i18n/' + lang + '.json')
      .then(function (r) { return r.json(); })
      .then(function (d) { dicts[lang] = d; })
      .catch(function () { dicts[lang] = {}; });
  }
  var CJK = /[\u3400-\u9fff]/;
  var originals = new WeakMap();
  function tr(text, lang) {
    if (!text || lang === 'zh-Hans' || !CJK.test(text)) return text;
    var d = dicts[lang] || {};
    var t = text.trim();
    if (d[t] != null) return text.replace(t, d[t]);
    var en = dicts.en || {};
    if (lang !== 'en' && en[t] != null) {
      if (window.__i18nMissing.indexOf(t) < 0) window.__i18nMissing.push(t);
      return text.replace(t, en[t]); // 缺词回退英文并登记
    }
    return text;
  }
  function walk(node, lang) {
    if (node.nodeType === 3) {
      if (!originals.has(node)) originals.set(node, node.nodeValue);
      node.nodeValue = tr(originals.get(node), lang);
      return;
    }
    if (node.nodeType !== 1) return;
    ['placeholder', 'title'].forEach(function (attr) {
      if (node.hasAttribute && node.hasAttribute(attr)) {
        var k = attr + ':' + node.getAttribute(attr);
        if (!originals.has(k)) originals.set(k, node.getAttribute(attr));
        node.setAttribute(attr, tr(originals.get(k), lang));
      }
    });
    node.childNodes.forEach(function (c) { walk(c, lang); });
  }
  function fmtMoney(cents, currency) {
    var lang = getLang();
    return new Intl.NumberFormat(LOCALES[lang], { style: 'currency', currency: currency || 'CAD' }).format(cents / 100);
  }
  function fmtDate(d) {
    return new Intl.DateTimeFormat(LOCALES[getLang()], { dateStyle: 'medium' }).format(d);
  }
  window.ObsI18n = { getLang: getLang, setLang: setLang, fmtMoney: fmtMoney, fmtDate: fmtDate, SUPPORTED: SUPPORTED };
  var lang = getLang();
  document.documentElement.lang = lang;
  load('en').then(function () { return load(lang); }).then(function () {
    if (lang !== 'zh-Hans') {
      walk(document.body, lang);
      new MutationObserver(function (ms) {
        ms.forEach(function (m) { m.addedNodes.forEach(function (n) { walk(n, lang); }); });
      }).observe(document.body, { childList: true, subtree: true });
    }
  });
})();
