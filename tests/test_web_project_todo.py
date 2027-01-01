"""Real rendering and new draft creation from the project backlog."""
import json
import test_web_workbench as wb

client = wb.client
chrome_page = wb.chrome_page


def test_project_todo_selection_prepares_new_draft_without_sending(client, chrome_page):
    source = client.hub.cwd / "TODO.md"
    content = "# Roadmap\n- [ ] Fix inventory\n- [x] Done\n## UI\n- [ ] Better map <script>\n"
    source.write_text(content, encoding="utf-8")
    old = wb.create(client)
    page = chrome_page
    wb.start(page, client, old)
    page.eval("$('input').value='old unsent draft'; keepDraft(); saveDrafts()")
    page.eval("$('project-todo').click()")
    page.wait_for("Boolean(document.querySelector('.project-todo-row input[data-line=\"2\"]'))")
    assert page.eval("view.drawer") == "project-todo"
    assert page.eval("document.querySelectorAll('.project-todo-row').length") == 2
    assert page.eval("document.querySelector('.project-todo-rows script') === null")
    page.eval("document.querySelector('.project-todo-show input').click()")
    assert page.eval("document.querySelector('.project-todo-row input[data-line=\"3\"]').disabled")
    page.eval("document.querySelector('.project-todo-row input[data-line=\"2\"]').click();"
              "document.querySelector('.project-todo-row input[data-line=\"5\"]').click()")
    assert page.eval("document.querySelector('.project-todo-selected').textContent") == "2 selected"
    page.eval("document.querySelector('.project-todo-footer .ink').click()")
    page.wait_for(f"view.session !== {json.dumps(old)} && view.session && $('input').value.includes('TODO.md:5')")
    new = page.eval("view.session")
    assert page.eval("$('title').textContent") == "TODO: Fix inventory (+1)"
    assert "Fix inventory" in page.eval("$('input').value")
    assert "Better map <script>" in page.eval("$('input').value")
    assert "Done" not in page.eval("$('input').value")
    assert source.read_text(encoding="utf-8") == content
    assert client.hub.controller(old).agent.meta["model_calls"] == 0
    assert client.hub.controller(new).agent.meta["model_calls"] == 0
    page.wait_for("view.state && !atWork(view.state)")
    page.eval("void openSession(" + json.dumps(old) + ")")
    page.wait_for(f"view.session === {json.dumps(old)} && $('input').value === 'old unsent draft'")
    page.eval("void openSession(" + json.dumps(new) + ")")
    page.wait_for(f"view.session === {json.dumps(new)} && $('input').value.includes('Fix inventory')")
    assert not page.exceptions
