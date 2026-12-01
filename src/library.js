(() => {
    const form = document.querySelector(".search");
    const input = document.querySelector("#library-query");
    const results = document.querySelector("#library-results");
    const status = document.querySelector("#search-status");
    const views = document.querySelector(".views");
    let timer;
    let request;

    async function search() {
        const active = new AbortController();
        request = active;
        const url = new URL(form.action);
        const query = input.value.trim();
        const view = form.elements.namedItem("view");
        if (view) url.searchParams.set("view", view.value);
        if (query) url.searchParams.set("q", query);
        status.textContent = query ? "Đang tìm…" : "Đang tải thư mục…";
        try {
            const response = await fetch(url, { signal: active.signal });
            if (!response.ok) throw new Error("Unable to search");
            const page = new DOMParser().parseFromString(await response.text(), "text/html");
            const next = page.querySelector("#library-results");
            const nextStatus = page.querySelector("#search-status");
            const nextViews = page.querySelector(".views");
            if (!next || !nextStatus || !nextViews) throw new Error("Missing results");
            if (active.signal.aborted) return;
            results.replaceChildren(...next.childNodes);
            views.replaceChildren(...nextViews.childNodes);
            status.textContent = nextStatus.textContent;
            history.replaceState(null, "", url);
        } catch (error) {
            if (!active.signal.aborted) status.textContent = "Không tải được kết quả. Hãy thử lại.";
        }
    }

    function schedule(delay) {
        clearTimeout(timer);
        request?.abort();
        timer = setTimeout(search, delay);
    }

    form.addEventListener("submit", event => {
        event.preventDefault();
        schedule(0);
    });
    input.addEventListener("input", event => {
        if (!event.isComposing) schedule(180);
    });
    input.addEventListener("compositionend", () => schedule(180));
})();
