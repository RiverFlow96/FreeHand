"""Browser layout notifications should not cascade into intrusive error banners."""
import test_web_timeline as timeline

page = timeline.page


def test_layout_observer_defers_writes_and_disconnects(page):
    page.eval("""(() => {
      const probe = document.createElement('div');
      probe.style.cssText = 'position:fixed; top:0; left:0; width:30px; height:30px; visibility:hidden';
      document.body.append(probe);
      window.layoutProbe = probe;
      window.resizeWrites = 0;
      window.nativeDeliveries = 0;
      window.nativeObserver = new ResizeObserver(() => nativeDeliveries++);
      nativeObserver.observe(probe);
      window.deferredObserver = observeLayout(probe, () => {
        resizeWrites++;
        if (resizeWrites < 3) probe.style.width = (30 + resizeWrites) + 'px';
      });
    })()""")
    page.wait_for("resizeWrites === 3 && nativeDeliveries >= 3")
    assert page.eval("!view.diag.some(d => d.detail.includes('ResizeObserver loop'))")
    page.eval("deferredObserver.disconnect(); nativeObserver.disconnect(); layoutProbe.style.width = '100px'")
    page.eval("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))")
    assert page.eval("resizeWrites === 3")
    page.eval("layoutProbe.remove()")


def test_browser_resize_warning_is_diagnostic_without_displacing_existing_notices(page):
    page.eval("""(() => {
      notice('A real existing notice');
      const message = 'ResizeObserver loop completed with undelivered notifications.';
      for (let i = 0; i < 3; i++) dispatchEvent(new ErrorEvent('error', {message}));
    })()""")
    assert page.eval("view.diag.filter(d => d.where === 'layout').length === 1")
    assert "A real existing notice" in page.eval("$('notice').textContent")
    page.eval("dispatchEvent(new ErrorEvent('error', {message:'A real JavaScript exception', error:new Error('A real JavaScript exception')}))")
    assert "A real JavaScript exception" in page.eval("$('notice').textContent")
    assert page.eval("view.diag.at(-1).where") == "error"


def test_real_native_resize_loop_warning_does_not_change_layout(page):
    page.eval("""(() => {
      notice('');
      const probe = document.createElement('div');
      probe.style.cssText = 'position:fixed; width:30px; height:30px; visibility:hidden';
      document.body.append(probe);
      let changed = false;
      window.loopProbe = probe;
      window.loopObserver = new ResizeObserver(() => {
        if (!changed) { changed = true; probe.style.width = '31px'; }
      });
      loopObserver.observe(probe);
    })()""")
    page.wait_for("view.diag.some(d => d.where === 'layout' && d.detail.includes('ResizeObserver loop'))")
    assert page.eval("$('notice').hidden")
    page.eval("loopObserver.disconnect(); loopProbe.remove()")
