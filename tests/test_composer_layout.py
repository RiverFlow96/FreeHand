"""A long transcript cannot push the editor or sidebar footer off the screen."""
import test_web_workbench as wb

client = wb.client
chrome_page = wb.chrome_page
start = wb.start
from test_workbench import create


def test_long_conversation_scrolls_even_without_split_styles(client, chrome_page):
    page = chrome_page
    start(page, client, create(client))
    # Recreate a long history after the editor first became visible.
    page.eval("""window.fillLongLog = () => log.replaceChildren(...Array.from({length:100},
        (_,i)=>el('div','say','A long conversation '+i)));
        fillLongLog();""")
    for remove_style in (False, True):
        if remove_style:
            # A slow or failed stylesheet must not leave the main conversation unusable.
            page.eval("""document.querySelector('link[href*="split.css"]').remove()""")
        for w, h in ((1900, 980), (1280, 720), (740, 640)):
            page.set_viewport(w, h)
            assert page.eval("""(() => {
                const inputRect = $('input').getBoundingClientRect();
                const form = $('composer').getBoundingClientRect();
                const dock = $('dock').getBoundingClientRect();
                return inputRect.height > 0 && form.bottom <= innerHeight && dock.bottom <= innerHeight
                    && log.clientHeight > 0 && log.scrollHeight > log.clientHeight;
            })()""")
            page.eval("log.scrollTop = 0")
            x, y = page.eval("(() => {const r=log.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()")
            page.call("Input.dispatchMouseEvent", {"type":"mouseWheel", "x":x, "y":y, "deltaX":0,"deltaY":400})
            page.wait_for("log.scrollTop > 0")
            assert page.eval("document.documentElement.scrollHeight <= innerHeight")
            if w > 760:
                assert page.eval("$('settings').getBoundingClientRect().bottom <= innerHeight")
            page.eval("$('input').focus(); $('input').value='draft'; $('input').dispatchEvent(new Event('input'))")
            assert page.eval("document.activeElement === $('input') && $('input').value === 'draft'")
        # A new reply may append a large batch while the user is typing.
        page.eval("fillLongLog()")
    assert not page.exceptions
