(() => {
    const byId = (id) => document.getElementById(id);
    const controls = [...document.querySelectorAll("[data-kind]")];
    const base = location.pathname.replace(/\/$/, "");
    const value = byId("value");
    const drafts = { note: "", clipboard: "" };
    let state, busy = false, expired = false, checking = false, revision = 0;

    function message(text, error = false) {
        byId("status").textContent = text;
        byId("status").toggleAttribute("data-error", error);
    }

    async function request(path, method = "GET", body) {
        const result = await fetch(base + path, { method, body, cache: "no-store" });
        if (path === "/state" && result.status === 410) expired = true;
        if (!result.ok) throw new Error(await result.text() || "Không thực hiện được thao tác.");
        return result;
    }

    function render(next) {
        const switched = state?.kind !== next.kind;
        const filesChanged = switched || JSON.stringify(state?.files) !== JSON.stringify(next.files);
        state = next;
        const folder = state.kind === "folder";
        const clipboard = state.kind === "clipboard";
        const text = clipboard || state.kind === "note";
        byId("direction").textContent = state.upload ? "Gửi sang máy tính" : "Nhận từ máy tính";
        controls.forEach((button) => button.setAttribute("aria-pressed", String(button.dataset.kind === state.kind)));
        byId("pick").hidden = text || !state.upload;
        byId("download").hidden = text || state.upload;
        byId("text").hidden = !text;
        byId("destination").textContent = state.destination ? "" : "Chọn thư mục lưu trên máy tính để nhận.";
        for (const id of ["file", "file-label"]) byId(id).hidden = folder;
        for (const id of ["folder", "folder-label", "folder-help"]) byId(id).hidden = !folder;
        byId("folder").disabled = busy || !state.destination;
        byId("file").disabled = busy || !state.destination;
        if (!state.upload && !text && filesChanged) {
            byId("waiting-file").hidden = state.files.length > 0;
            byId("files").replaceChildren(...state.files.map((file, index) => {
                const row = document.createElement("li");
                const name = document.createElement("span");
                const link = document.createElement("a");
                name.textContent = file.name;
                link.textContent = "Tải về";
                link.href = `${base}/${state.kind}/${index}`;
                link.download = file.name;
                row.append(name, link);
                return row;
            }));
        }
        value.readOnly = !state.upload;
        if (text && !state.upload && value.value !== (state.text ?? "")) value.value = state.text ?? "";
        if (text && state.upload && switched) value.value = drafts[state.kind];
        byId("text-label").textContent = clipboard ? "Văn bản trong bảng nhớ tạm" : "Ghi chú";
        byId("paste").hidden = !(clipboard && state.upload);
        byId("text-action").textContent = state.upload ? "Gửi văn bản" : "Sao chép vào bảng nhớ tạm";
        byId("text-action").disabled = busy || (!state.upload && !state.text);
    }

    async function refresh() {
        if (expired || busy || checking) return;
        checking = true;
        const before = revision;
        try {
            const next = await (await request("/state")).json();
            if (before === revision && !busy) render(next);
        } catch (error) {
            message(error.message, true);
        } finally {
            checking = false;
        }
    }

    controls.forEach((button) => button.addEventListener("click", async () => {
        if (!state || busy || expired || state.kind === button.dataset.kind) return;
        busy = true;
        revision++;
        try {
            await request("/kind", "PUT", button.dataset.kind);
            message("");
        } catch (error) {
            message(error.message, true);
        } finally {
            busy = false;
            await refresh();
        }
    }));

    value.addEventListener("input", () => {
        if (!value.readOnly && state) drafts[state.kind] = value.value;
    });

    byId("paste").addEventListener("click", async () => {
        try {
            if (!navigator.clipboard?.readText) throw new Error();
            value.value = await navigator.clipboard.readText();
            drafts.clipboard = value.value;
        } catch {
            value.focus();
            message("Hãy dán văn bản vào ô bằng lệnh Dán của điện thoại.");
        }
    });

    byId("text-action").addEventListener("click", async () => {
        if (!state || busy) return;
        if (state.upload) {
            try {
                await request("/" + state.kind, "PUT", value.value);
                message("Đã gửi văn bản.");
            } catch (error) {
                message(error.message, true);
            }
            return;
        }
        try {
            if (navigator.clipboard?.writeText) {
                await navigator.clipboard.writeText(value.value);
            } else {
                value.focus();
                value.select();
                if (!document.execCommand("copy")) throw new Error();
            }
            message("Đã chép vào bảng nhớ tạm.");
        } catch {
            value.focus();
            value.select();
            message("Hãy dùng lệnh Sao chép của điện thoại để lưu văn bản.");
        }
    });

    function upload(file, path, name, updateProgress) {
        return new Promise((resolve, reject) => {
            const xhr = new XMLHttpRequest();
            xhr.open("PUT", base + path);
            xhr.setRequestHeader("X-Transfer-Name", encodeURIComponent(name));
            xhr.upload.onprogress = (event) => {
                if (event.lengthComputable && event.total) updateProgress(event.loaded / event.total);
            };
            xhr.onload = () => xhr.status === 201 ? resolve() : reject(new Error(xhr.responseText || "Không gửi được tệp."));
            xhr.onerror = () => reject(new Error("Mất kết nối với máy tính."));
            xhr.send(file);
        });
    }

    for (const id of ["file", "folder"]) {
        byId(id).addEventListener("change", async (event) => {
            const input = event.target;
            const files = [...input.files];
            if (!files.length || busy) return;
            if (files.some((file) => file.size > 2 * 1024 ** 3)) {
                message("Mỗi tệp gửi tối đa 2 GB.", true);
                input.value = "";
                return;
            }
            busy = true;
            render(state);
            const folders = id === "folder";
            const progress = byId("progress");
            progress.hidden = false;
            progress.value = 0;
            let path = "";
            try {
                if (folders) {
                    const root = files[0].webkitRelativePath.split("/")[0];
                    const ticket = await (await request("/folder", "POST", root)).text();
                    path = "/folder/" + ticket;
                }
                for (const [index, file] of files.entries()) {
                    message(`Đang gửi ${file.name}…`);
                    const name = folders ? file.webkitRelativePath.split("/").slice(1).join("/") : file.name;
                    await upload(file, path, name, (part) => { progress.value = 100 * (index + part) / files.length; });
                }
                if (folders) await request(path, "POST");
                progress.value = 100;
                message(folders ? "Đã gửi thư mục." : "Đã gửi tệp.");
            } catch (error) {
                if (path) {
                    try { await request(path, "DELETE"); } catch { /* the session may already be gone */ }
                }
                message(error.message, true);
            } finally {
                input.value = "";
                busy = false;
                render(state);
                await refresh();
            }
        });
    }
    refresh();
    setInterval(refresh, 1000);
})();
