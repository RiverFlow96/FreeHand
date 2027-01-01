"""The desktop update button is wired to the existing native bridge."""
import test_web_workbench as wb

client = wb.client
chrome_page = wb.chrome_page


def test_update_button_checks_without_duplicate_requests(client, chrome_page):
    page = chrome_page
    page.call("Page.addScriptToEvaluateOnNewDocument", {"source": """
        window.updateCalls = 0;
        window.freehandDesktop = {platform: 'linux', checkUpdates: () => {
            updateCalls++;
            return new Promise(resolve => window.finishUpdateCheck = resolve);
        }};
    """})
    sid = wb.create(client)
    wb.start(page, client, sid)
    assert page.eval("!$('check-updates').hidden && $('check-updates').closest('.brand-tools') !== null")
    page.eval("$('check-updates').click(); $('check-updates').click()")
    assert page.eval("updateCalls === 1 && $('check-updates').disabled")
    page.eval("finishUpdateCheck({message: 'Your source branch is up to date.'})")
    page.wait_for("!$('check-updates').disabled && document.body.innerText.includes('Your source branch is up to date.')")
    assert page.eval("view.session") == sid
    assert not page.exceptions
