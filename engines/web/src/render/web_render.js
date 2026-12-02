// engine-web 的渲染（src/render/webkit.rs 用 osascript -l JavaScript 跑）：离屏 WKWebView，交回渲染后的 DOM。
// 从 Peck 的 web_render.js 搬来（docs/decisions/0009）。参数是一个 JSON：
// {url, documents, deny, allowPrivate, testOrigin, rulesDir, limit, proxyPort, timeoutMs, quietMs, settleMs, appName}
ObjC.import('AppKit');
ObjC.import('WebKit');
ObjC.import('Network');
// 系统的 BridgeSupport 里没有这个（macOS 14 起才有的接口），自己绑。
ObjC.bindFunction('nw_proxy_config_create_socksv5', ['id', ['id']]);

// 在页面脚本前登记 fetch / XHR 和 DOM 的动静；资源计时也算上图片、脚本这类加载。
function observeActivity(quietMs) {
  let lastChange = performance.now();
  let pending = 0;
  const changed = () => { lastChange = performance.now(); };
  const completed = () => { pending--; changed(); };
  new MutationObserver(changed).observe(document, {
    childList: true, subtree: true, characterData: true, attributes: true,
  });
  new PerformanceObserver(changed).observe({ entryTypes: ['resource'] });
  const fetch = window.fetch;
  window.fetch = function () {
    pending++;
    return fetch.apply(this, arguments).finally(completed);
  };
  const send = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function () {
    this.addEventListener('loadend', completed, { once: true });
    pending++;
    try {
      return send.apply(this, arguments);
    } catch (error) {
      this.removeEventListener('loadend', completed);
      completed();
      throw error;
    }
  };
  window.__engineWebQuiet = () => pending === 0 && performance.now() - lastChange >= quietMs;
}

// 取渲染后的 DOM：去掉脚本、样式这类（网页里的 JSON 数据块留着，站点规则要读），超过上限只留前面。
function readDocument(limit) {
  const root = document.documentElement.cloneNode(true);
  root.querySelectorAll('script,style,noscript,template,iframe').forEach(el => {
    const type = (el.getAttribute('type') || '').trim().toLowerCase();
    if (el.tagName === 'SCRIPT' && (type === 'application/ld+json' || type === 'application/json')) return;
    el.remove();
  });
  const bytes = new TextEncoder().encode('<!DOCTYPE html>\n' + root.outerHTML);
  const partial = bytes.length > limit;
  const html = new TextDecoder().decode(bytes.subarray(0, limit), { stream: partial });
  return JSON.stringify({ url: location.href, html, partial });
}

function run(argv) {
  const cfg = JSON.parse(argv[0]);
  const deadline = Date.now() + cfg.timeoutMs;
  const spin = () => $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.05));
  const fail = (error, url) => JSON.stringify({ error, url });
  const unwrap = v => v && !v.isNil() ? ObjC.unwrap(v) : null;
  $.NSApplication.sharedApplication.setActivationPolicy($.NSApplicationActivationPolicyProhibited);

  // 页面本身只能在同一个网站；子资源可以来自 CDN。网址里写明的本机、内网地址先拦下（解析出来的由代理管）；
  // App 的禁止名单每种资源都拦。url-filter 不认 |，一条一条写。
  const rule = (filter, type, resources) => {
    const trigger = { 'url-filter': filter };
    if (resources) trigger['resource-type'] = resources;
    return { trigger, action: { type } };
  };
  const rules = [rule('.*', 'block', ['document'])];
  for (const filter of cfg.documents) rules.push(rule(filter, 'ignore-previous-rules', ['document']));
  rules.push(rule('^file:', 'block'));
  if (!cfg.allowPrivate) {
    const local = [
      '[^.:/]+\\.?[:/]', // 没有点的主机（含 localhost）
      '[^/:]+\\.localhost\\.?[:/]', '[^/:]+\\.local\\.?[:/]', '[^/:]+\\.internal\\.?[:/]',
      '0\\.', '10\\.', '127\\.', '169\\.254\\.', '192\\.168\\.', '192\\.0\\.0\\.',
      '172\\.1[6-9]\\.', '172\\.2[0-9]\\.', '172\\.3[01]\\.',
      '100\\.[6-9][0-9]\\.', '100\\.1[01][0-9]\\.', '100\\.12[0-7]\\.',
      '22[4-9]\\.', '23[0-9]\\.', '255\\.255\\.255\\.255[:/]',
      '\\[::', '\\[f[cd]', '\\[fe[89ab]', '\\[ff',
    ];
    for (const protocol of ['https?', 'wss?']) {
      for (const prefix of local) rules.push(rule('^' + protocol + '://' + prefix, 'block'));
    }
  }
  if (cfg.testOrigin) {
    // 只有测试：放开本机起的那一个夹具（放在禁止名单前面，名单照样管它）
    rules.push(rule('^' + cfg.testOrigin.replace(/[.*+?^$(){}|[\]\\/]/g, '\\$&') + '/', 'ignore-previous-rules'));
  }
  for (const protocol of ['https?', 'wss?']) rules.push(rule('^' + protocol + '://[^/]*@', 'block'));
  for (const filter of cfg.deny) rules.push(rule(filter, 'block'));
  const store = $.WKContentRuleListStore.storeWithURL($.NSURL.fileURLWithPath(cfg.rulesDir));
  let compiled = false, list, ruleError;
  store.compileContentRuleListForIdentifierEncodedContentRuleListCompletionHandler('engine-web', JSON.stringify(rules), (result, error) => {
    list = result;
    ruleError = error;
    compiled = true;
  });
  const compileBy = Math.min(deadline, Date.now() + 4000);
  while (!compiled && Date.now() < compileBy) spin();
  if (!compiled || !list || list.isNil()) {
    return fail('WebKit 的拦截规则没装好（' + (unwrap(ruleError && ruleError.localizedDescription) || '超时') + '）。');
  }

  // 连接都走引擎的代理（webkit.rs 起的，查过解析出来的 IP 再连）；配不上就不渲染。WebRTC 不走代理，关掉。
  const data = $.WKWebsiteDataStore.nonPersistentDataStore;
  const proxy = $.nw_proxy_config_create_socksv5($.nw_endpoint_create_host('127.0.0.1', String(cfg.proxyPort)));
  if (!cfg.proxyPort || !proxy || !data.respondsToSelector('setProxyConfigurations:')) return fail('WebKit 的代理没配上。');
  data.proxyConfigurations = $.NSArray.arrayWithObject(proxy);
  if (Number(data.proxyConfigurations.count) !== 1) return fail('WebKit 的代理没配上。');
  const config = $.WKWebViewConfiguration.alloc.init;
  config.websiteDataStore = data;
  if (cfg.appName) config.applicationNameForUserAgent = cfg.appName;
  config.preferences.javaScriptCanOpenWindowsAutomatically = false;
  if (!config.preferences.respondsToSelector('_setPeerConnectionEnabled:')) return fail('关不了 WebKit 的 WebRTC。');
  config.preferences._setPeerConnectionEnabled(false);
  config.userContentController.addContentRuleList(list);
  config.userContentController.addUserScript($.WKUserScript.alloc.initWithSourceInjectionTimeForMainFrameOnly(
    '(' + observeActivity.toString() + ')(' + Number(cfg.quietMs) + ')', $.WKUserScriptInjectionTimeAtDocumentStart, true
  ));

  let loadedAt = 0, loadError = '', failedUrl;
  const failed = (view, navigation, error) => {
    if (Number(error.code) !== -999) {
      loadError = (unwrap(error.localizedDescription) || '打开网页没成') + '。';
      failedUrl = unwrap(error.userInfo.objectForKey($.NSURLErrorFailingURLStringErrorKey));
    }
  };
  ObjC.registerSubclass({
    name: 'EngineWebRenderNavigation', protocols: ['WKNavigationDelegate'],
    methods: {
      'webView:didStartProvisionalNavigation:': () => { loadedAt = 0; },
      'webView:didFinishNavigation:': () => { loadedAt = Date.now(); },
      'webView:didFailNavigation:withError:': failed,
      'webView:didFailProvisionalNavigation:withError:': failed,
      'webViewWebContentProcessDidTerminate:': () => { loadError = 'WebKit 的网页进程退出了。'; },
    },
  });
  const frame = $.NSMakeRect(0, 0, 1360, 860);
  const web = $.WKWebView.alloc.initWithFrameConfiguration(frame, config);
  const delegate = $.EngineWebRenderNavigation.alloc.init;
  web.navigationDelegate = delegate;
  const win = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer(
    $.NSMakeRect(-30000, -30000, 1360, 860), $.NSWindowStyleMaskBorderless, $.NSBackingStoreBuffered, false
  );
  win.contentView = web;
  win.orderBack(null);

  const evaluate = code => {
    let done = false, value, problem;
    web.evaluateJavaScriptCompletionHandler(code, (result, error) => {
      value = unwrap(result);
      problem = unwrap(error && error.localizedDescription);
      done = true;
    });
    while (!done && !loadError && Date.now() < deadline) spin();
    return { value, problem };
  };
  web.loadRequest($.NSURLRequest.requestWithURL($.NSURL.URLWithString(cfg.url)));
  while (!loadError && Date.now() < deadline) {
    if (loadedAt && !web.isLoading) {
      const elapsed = Date.now() - loadedAt;
      if (elapsed >= cfg.quietMs && (elapsed >= cfg.settleMs || evaluate('window.__engineWebQuiet?.() === true').value === true)) {
        const read = evaluate('(' + readDocument.toString() + ')(' + Number(cfg.limit) + ')');
        if (loadError) break;
        if (loadedAt && !web.isLoading) return read.value || fail(read.problem ? read.problem + '。' : '取渲染后的网页超时了。');
      }
    }
    spin();
  }
  return fail(loadError || 'WebKit 没在限时内加载完。', failedUrl);
}
