// Progressive enhancement: the page is complete without this file.
if (navigator.clipboard) {
  const status = document.createElement("p");
  status.className = "visually-hidden";
  status.setAttribute("role", "status");
  document.body.append(status);

  for (const block of document.querySelectorAll(".command")) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy";
    let heading = block.previousElementSibling;
    while (heading && heading.tagName !== "H3") heading = heading.previousElementSibling;
    button.setAttribute("aria-label", `Copy commands: ${heading?.textContent ?? "quickstart"}`);
    for (const label of ["Copy", "Copied"]) {
      const span = document.createElement("span");
      span.textContent = label;
      button.append(span);
    }

    let timer;
    button.addEventListener("click", async () => {
      const commands = block.querySelector("code");
      try {
        await navigator.clipboard.writeText(commands.textContent);
      } catch {
        getSelection().selectAllChildren(commands);
        status.textContent = "Copy failed. The commands are selected, so copy them with your keyboard.";
        return;
      }
      button.dataset.copied = "";
      status.textContent = "Commands copied.";
      clearTimeout(timer);
      timer = setTimeout(() => {
        delete button.dataset.copied;
        status.textContent = "";
      }, 2000);
    });

    block.append(button);
  }
}
