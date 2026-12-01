(() => {
    const input = document.querySelector("#send-file");
    const progress = document.querySelector("#progress");
    const status = document.querySelector("#status");

    function message(text, error = false) {
        status.textContent = text;
        status.toggleAttribute("data-error", error);
    }

    input.addEventListener("change", () => {
        const file = input.files[0];
        if (!file) return;
        if (file.size > 2 * 1024 * 1024 * 1024) {
            message("Tệp vượt quá 2 GB.", true);
            input.value = "";
            return;
        }
        input.disabled = true;
        progress.hidden = false;
        progress.value = 0;
        message(`Đang gửi ${file.name}…`);
        const request = new XMLHttpRequest();
        request.open("PUT", location.pathname);
        request.setRequestHeader("X-Transfer-Name", encodeURIComponent(file.name));
        request.upload.addEventListener("progress", event => {
            if (event.lengthComputable && event.total) progress.value = 100 * event.loaded / event.total;
        });
        request.addEventListener("load", () => {
            const ok = request.status === 201;
            if (ok) progress.value = 100;
            message(request.responseText || "Không gửi được tệp.", !ok);
        });
        request.addEventListener("error", () => message("Mất kết nối với máy tính. Hãy thử lại.", true));
        request.addEventListener("loadend", () => {
            input.disabled = false;
            input.value = "";
        });
        request.send(file);
    });
})();
