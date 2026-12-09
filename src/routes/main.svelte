<script lang="ts">
    import { invoke } from "@tauri-apps/api/core";
    import { onDestroy, onMount } from "svelte";
    import Settings from "./settings.svelte";

    const ShowIcon = "/icons/visible.png";
    const HideIcon = "/icons/hide.png";
    const DeleteIcon = "/icons/delete.png";
    const CopyIcon = "/icons/copy.png";
    const SiteIcon = "/icons/site.png";
    const AddIcon = "/icons/add.png";
    const RefreshIcon = "/icons/refresh.png";
    const SearchIcon = "/icons/search.png";
    const SettingsIcon = "/icons/settings.png";
    const OtpIcon = "/icons/otp.png";
    const PasswordIcon = "/icons/password.png";

    interface ServiceSummary {
        id: number;
        site: string;
        login: string;
    }

    interface PasswordEntry {
        password: string;
    }

    interface ViewingPassword {
        loading?: boolean;
        password?: string;
        timer?: ReturnType<typeof setTimeout>;
    }

    export let selectedFile = "";
    export let onLogout: () => void | Promise<void> = () => {};

    let showDeleteModal = false;
    let serviceToDelete: ServiceSummary | null = null;
    let error = "";
    let copied = "";
    let newSite = "";
    let newLogin = "";
    let newPassword = "";
    let showNewPassword = false;
    let addingPassword = false;
    let services: ServiceSummary[] = [];
    let viewingPasswords = new Map<number, ViewingPassword>();
    let isLoading = true;
    let activeSection: "passwords" | "totp" = "passwords";
    let showAddModal = false;
    let copiedTimer: ReturnType<typeof setTimeout> | undefined;
    let searchQuery = "";
    let searchTimer: ReturnType<typeof setTimeout> | undefined;
    let searchVersion = 0;
    let isSearching = false;
    let totalServices = 0;
    let showSettings = false;
    let autoLockSeconds = 300;
    let clipboardClearSeconds = 30;
    let remainingLockSeconds = 300;
    let lockTimer: ReturnType<typeof setInterval> | undefined;
    let lastTouchSent = 0;
    let clipboardSeconds: number | null = null;
    let clipboardTimer: ReturnType<typeof setInterval> | undefined;

    onMount(async () => {
        await Promise.all([loadServices(), loadTimeoutSettings()]);
        lockTimer = setInterval(() => {
            remainingLockSeconds = Math.max(0, remainingLockSeconds - 1);
        }, 1000);
    });

    onDestroy(() => {
        clearViewingPasswords();
        if (copiedTimer) clearTimeout(copiedTimer);
        if (searchTimer) clearTimeout(searchTimer);
        if (lockTimer) clearInterval(lockTimer);
        if (clipboardTimer) clearInterval(clipboardTimer);
        searchVersion += 1;
        newPassword = "";
    });

    function errorText(reason: unknown): string {
        if (typeof reason === "string") return reason;
        if (reason instanceof Error) return reason.message;
        return String(reason);
    }

    async function handleVaultError(reason: unknown, fallback: string) {
        if (errorText(reason).includes("Vault is locked")) {
            await onLogout();
            return;
        }
        error = fallback;
    }

    async function loadTimeoutSettings() {
        try {
            const settings = await invoke<{
                auto_lock_seconds?: number;
                clipboard_clear_seconds?: number;
            }>("get_settings");
            autoLockSeconds = settings.auto_lock_seconds ?? 300;
            clipboardClearSeconds = settings.clipboard_clear_seconds ?? 30;
            remainingLockSeconds = autoLockSeconds;
        } catch {
            autoLockSeconds = 300;
            clipboardClearSeconds = 30;
        }
    }

    function handleUserActivity() {
        remainingLockSeconds = autoLockSeconds;
        const now = Date.now();
        if (now - lastTouchSent >= 15_000) {
            lastTouchSent = now;
            void invoke("touch_vault").catch(() => {});
        }
    }

    function formatCountdown(seconds: number): string {
        const minutes = Math.floor(seconds / 60).toString().padStart(2, "0");
        const remainder = (seconds % 60).toString().padStart(2, "0");
        return `${minutes}:${remainder}`;
    }

    function stopClipboardCountdown() {
        if (clipboardTimer) clearInterval(clipboardTimer);
        clipboardTimer = undefined;
        clipboardSeconds = null;
    }

    function startClipboardCountdown() {
        stopClipboardCountdown();
        clipboardSeconds = clipboardClearSeconds;
        clipboardTimer = setInterval(() => {
            if (clipboardSeconds === null || clipboardSeconds <= 1) {
                stopClipboardCountdown();
                copied = "";
            } else {
                clipboardSeconds -= 1;
            }
        }, 1000);
    }

    async function loadServices() {
        const request = ++searchVersion;
        isLoading = true;
        isSearching = true;
        const query = searchQuery.trim();

        try {
            const result = query
                ? await invoke<ServiceSummary[]>("search_services", { query })
                : await invoke<ServiceSummary[]>("list_services");
            if (request !== searchVersion) return;

            services = result;
            if (!query) totalServices = result.length;
            error = "";
        } catch (reason) {
            if (request === searchVersion) {
                await handleVaultError(reason, "Не удалось загрузить список сервисов");
            }
        } finally {
            if (request === searchVersion) {
                isLoading = false;
                isSearching = false;
            }
        }
    }

    function scheduleSearch() {
        if (searchTimer) clearTimeout(searchTimer);
        searchTimer = setTimeout(() => void loadServices(), 200);
    }

    function openSettings() {
        clearViewingPasswords();
        showSettings = true;
    }

    async function closeSettings() {
        await loadTimeoutSettings();
        showSettings = false;
    }

    async function copySite(site: string) {
        await copyToClipboard(site, "Сайт");
    }

    async function copyLogin(login: string) {
        await copyToClipboard(login, "Логин");
    }

    function isLongText(text: string) {
        return text.length > 20;
    }

    function switchSection(section: "passwords" | "totp") {
        if (section === "totp") {
            alert("Функция TOTP ещё не реализована");
            return;
        }
        activeSection = section;
    }

    function openAddModal() {
        showAddModal = true;
    }

    function closeAddModal() {
        showAddModal = false;
        newSite = "";
        newLogin = "";
        newPassword = "";
        showNewPassword = false;
    }

    function removeViewingPassword(id: number) {
        const entry = viewingPasswords.get(id);
        if (entry?.timer) clearTimeout(entry.timer);
        if (entry?.password) entry.password = "";
        viewingPasswords.delete(id);
        viewingPasswords = new Map(viewingPasswords);
    }

    function clearViewingPasswords() {
        for (const entry of viewingPasswords.values()) {
            if (entry.timer) clearTimeout(entry.timer);
            if (entry.password) entry.password = "";
        }
        viewingPasswords.clear();
        viewingPasswords = new Map();
    }

    async function handlePasswordView(service: ServiceSummary) {
        if (viewingPasswords.has(service.id)) {
            removeViewingPassword(service.id);
            return;
        }

        const request: ViewingPassword = { loading: true };
        viewingPasswords.set(service.id, request);
        viewingPasswords = new Map(viewingPasswords);

        try {
            const passwordEntry = await invoke<PasswordEntry>("get_password", { id: service.id });
            if (viewingPasswords.get(service.id) !== request) {
                passwordEntry.password = "";
                return;
            }

            const timer = setTimeout(() => removeViewingPassword(service.id), 10_000);
            viewingPasswords.set(service.id, { password: passwordEntry.password, timer });
            passwordEntry.password = "";
            viewingPasswords = new Map(viewingPasswords);
        } catch (reason) {
            removeViewingPassword(service.id);
            await handleVaultError(reason, "Не удалось получить пароль");
        }
    }

    async function copyToClipboard(text: string, type = "") {
        stopClipboardCountdown();
        try {
            await navigator.clipboard.writeText(text);
            copied = type ? `${type} скопирован в буфер обмена` : "Текст скопирован";
            if (copiedTimer) clearTimeout(copiedTimer);
            copiedTimer = setTimeout(() => copied = "", 3_000);
        } catch {
            error = "Ошибка копирования в буфер обмена";
        }
    }

    async function copyPasswordDirect(service: ServiceSummary) {
        try {
            await invoke("copy_password", { id: service.id });
            copied = "Буфер очистится через";
            startClipboardCountdown();
        } catch (reason) {
            await handleVaultError(reason, "Не удалось скопировать пароль");
        }
    }

    async function addNewPassword() {
        const site = newSite.trim();
        const login = newLogin.trim();
        if (!site || !login || !newPassword) {
            error = "Все поля должны быть заполнены";
            return;
        }

        try {
            addingPassword = true;
            await invoke("add_password", { site, login, password: newPassword });
            totalServices += 1;
            newPassword = "";
            showNewPassword = false;
            await loadServices();
            closeAddModal();
        } catch (reason) {
            await handleVaultError(reason, "Не удалось добавить пароль");
        } finally {
            addingPassword = false;
        }
    }

    function deleteService(service: ServiceSummary) {
        serviceToDelete = service;
        showDeleteModal = true;
    }

    async function confirmDelete() {
        const service = serviceToDelete;
        if (!service) return;

        try {
            await invoke("delete_password", { id: service.id });
            totalServices = Math.max(0, totalServices - 1);
            services = services.filter((entry) => entry.id !== service.id);
            removeViewingPassword(service.id);
            error = "";
            closeDeleteModal();
        } catch (reason) {
            await handleVaultError(reason, "Не удалось удалить пароль");
        }
    }

    function closeDeleteModal() {
        showDeleteModal = false;
        serviceToDelete = null;
    }

    function toggleNewPasswordVisibility() {
        showNewPassword = !showNewPassword;
    }
</script>



<svelte:window on:click={handleUserActivity} on:keydown={handleUserActivity} />

{#if showSettings}
    <Settings onBack={closeSettings} />
{:else}
<div class="main-interface">
    <header>
        <h1>Мое хранилище</h1>
        <div class="header-actions">
            <span class="lock-timer" title="Время до автоматической блокировки">
                До блокировки: {formatCountdown(remainingLockSeconds)}
            </span>
            <button on:click={openSettings} class="settings-open-btn" title="Настройки">
                <img src={SettingsIcon} alt="" class="icon" />
                <span>Настройки</span>
            </button>
            <span class="file-indicator">Файл: {selectedFile}</span>
            <button on:click={onLogout} class="logout-btn">Выйти</button>
        </div>
    </header>

    {#if error}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="global-error" on:click={() => error = ''}>
            {error}
        </div>
    {/if}

    {#if copied}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="global-copied" on:click={() => copied = ''}>
            {copied}{#if clipboardSeconds !== null} {clipboardSeconds} с{/if}
        </div>
    {/if}

    <div class="content-layout">
        <nav class="sidebar">
            <div class="nav-section">
                <h3>Разделы</h3>
                <div class="nav-items">
                    <button 
                        class:nav-item-active={activeSection === 'passwords'}
                        class="nav-item"
                        on:click={() => switchSection('passwords')}
                    >
                        <img src={PasswordIcon} alt="Пароли" class="nav-icon icon" />
                        <span>Пароли</span>
                    </button>
                    <button 
                        class:nav-item-active={activeSection === 'totp'}
                        class="nav-item"
                        on:click={() => switchSection('totp')}
                    >
                        <img src={OtpIcon} alt="TOTP" class="nav-icon icon" />
                        <span>TOTP</span>
                    </button>
                </div>
            </div>
            
            <div class="sidebar-footer">
                <div class="stats">
                    <span class="stat-count">{totalServices}</span>
                    <span>сервисов</span>
                </div>
            </div>
        </nav>

        <main class="main-content">
            {#if activeSection === 'passwords'}
                <div class="content-header">
                    <h2>Сохраненные пароли</h2>
                    <div class="content-actions">
                        <div class="search-field">
                            <img src={SearchIcon} alt="" class="icon search-icon" />
                            <input
                                type="search"
                                bind:value={searchQuery}
                                on:input={scheduleSearch}
                                maxlength="256"
                                autocomplete="off"
                                spellcheck="false"
                                placeholder="Сайт или логин"
                                aria-label="Поиск по сайту или логину"
                            />
                            {#if isSearching}
                                <div class="spinner small-spinner"></div>
                            {/if}
                            {#if searchQuery}
                                <button
                                    type="button"
                                    class="search-clear"
                                    aria-label="Очистить поиск"
                                    on:click={() => { searchQuery = ""; scheduleSearch(); }}
                                >×</button>
                            {/if}
                        </div>
                        {#if searchQuery.trim()}
                            <span class="search-results">{services.length} из {totalServices}</span>
                        {/if}
                        <button 
                            on:click={loadServices} 
                            class="icon-btn refresh-btn"
                            title="Обновить список"
                            disabled={isLoading}
                        >
                            {#if isLoading}
                                <div class="spinner small-spinner"></div>
                            {:else}
                                <img src={RefreshIcon} alt="Обновить" class="icon" />
                            {/if}
                        </button>
                    </div>
                </div>

                <div class="cards-grid">
                    <!-- svelte-ignore a11y_click_events_have_key_events -->
                    <!-- svelte-ignore a11y_no_static_element_interactions -->
                    <div class="add-card" on:click={openAddModal}>
                        <div class="add-card-content">
                            <div class="add-icon">
                                <img src={AddIcon} alt="Добавить" class="icon"/>
                            </div>
                            <span class="add-text">Добавить пароль</span>
                        </div>
                    </div>

                    {#if searchQuery.trim() && services.length === 0}
                        <div class="empty-search">
                            <img src={SearchIcon} alt="" class="icon" />
                            <p>По запросу «{searchQuery.trim()}» ничего не найдено</p>
                            <span>Измените запрос или очистите поиск</span>
                        </div>
                    {/if}

                    <!-- Карточки существующих сервисов -->
                    {#each services as service}
                        <div class="password-card">
                            <div class="card-header">
                                <div class="site-info">
                                    <div class="site-icon">
                                        {service.site.charAt(0).toUpperCase()}
                                    </div>
                                    <div class="site-details">
                                        <!-- svelte-ignore a11y_click_events_have_key_events -->
                                        <!-- svelte-ignore a11y_no_static_element_interactions -->
                                        <div class="text-container site-name-container" 
                                            class:long-text={isLongText(service.site)}
                                            on:click={() => copySite(service.site)}>
                                            <h3 class="site-name" title={service.site}>{service.site}</h3>
                                            {#if isLongText(service.site)}
                                                <div class="fade-overlay"></div>
                                            {/if}
                                        </div>
                                        <!-- svelte-ignore a11y_click_events_have_key_events -->
                                        <!-- svelte-ignore a11y_no_static_element_interactions -->
                                        <div class="text-container login-container"
                                            class:long-text={isLongText(service.login)}
                                            on:click={() => copyLogin(service.login)}>
                                            <p class="login" title={service.login}>{service.login}</p>
                                            {#if isLongText(service.login)}
                                                <div class="fade-overlay"></div>
                                            {/if}
                                        </div>
                                    </div>
                                </div>
                                <div class="card-actions">
                                    <button 
                                        on:click={() => deleteService(service)} 
                                        class="icon-btn delete-btn"
                                        title="Удалить сервис"
                                    >
                                        <img src={DeleteIcon} alt="Удалить" class="icon" />
                                    </button>
                                </div>
                            </div>
                            
                            <div class="card-body">
                                <div class="password-row">
                                    <div class="password-display">
                                        {#if viewingPasswords.has(service.id)}
                                            {#if viewingPasswords.get(service.id)?.loading}
                                                <div class="spinner small-spinner"></div>
                                            {:else}
                                                <span class="password-text">{viewingPasswords.get(service.id)?.password}</span>
                                            {/if}
                                        {:else}
                                            <span class="password-masked">••••••••••</span>
                                        {/if}
                                    </div>
                                    
                                    <div class="password-actions">
                                        <!-- Кнопка безопасного копирования (всегда доступна) -->
                                        <button 
                                            on:click={() => copyPasswordDirect(service)}
                                            class="icon-btn copy-btn"
                                            title="Скопировать пароль (без отображения)"
                                        >
                                            <img src={CopyIcon} alt="Скопировать" class="icon" />
                                        </button>
                                        
                                        <!-- Кнопка просмотра пароля -->
                                        <button 
                                            on:click={() => handlePasswordView(service)}
                                            class="icon-btn view-btn"
                                            title={viewingPasswords.has(service.id) ? "Скрыть пароль" : "Показать пароль"}
                                        >
                                            <img 
                                                src={viewingPasswords.has(service.id) ? HideIcon : ShowIcon} 
                                                alt={viewingPasswords.has(service.id) ? "Скрыть" : "Показать"} 
                                                class="icon" 
                                            />
                                        </button>
                                    </div>
                                </div>
                            </div>
                        </div>
                    {/each}
                </div>

            {:else if activeSection === 'totp'}
                <div class="empty-section">
                    <div class="empty-icon">⏱️</div>
                    <h2>TOTP пока не доступен</h2>
                    <p>Эта функция находится в разработке и будет добавлена в ближайшем обновлении.</p>
                </div>
            {/if}
        </main>
    </div>
</div>
{/if}

{#if showAddModal}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="modal-overlay" on:click={closeAddModal}>
        <div class="modal-content" on:click|stopPropagation>
            <div class="modal-header">
                <h2>Добавить новый пароль</h2>
                <button class="modal-close" on:click={closeAddModal}>×</button>
            </div>
            
            <div class="modal-body">
                <div class="form-group">
                    <label for="site">Сайт или приложение</label>
                    <div class="input-with-icon">
                        <img src={SiteIcon} alt="Сайт" class="input-icon icon" />
                        <input 
                            id="site" 
                            type="text" 
                            bind:value={newSite}
                            placeholder="example.com"
                            maxlength="512"
                            class="input-field"
                        />
                    </div>
                </div>
                
                <div class="form-group">
                    <label for="login">Логин</label>
                    <input 
                        id="login" 
                        type="text" 
                        bind:value={newLogin}
                        placeholder="username@example.com"
                        maxlength="1024"
                        class="input-field"
                    />
                </div>
                
                <div class="form-group">
                    <label for="password">Пароль</label>
                    <div class="password-wrapper">
                        <input 
                            id="password" 
                            type={showNewPassword ? "text" : "password"} 
                            bind:value={newPassword}
                            placeholder="••••••••••••••••"
                            autocomplete="new-password"
                            maxlength="65536"
                            class="input-field"
                        />
                        <button 
                            type="button" 
                            on:click={toggleNewPasswordVisibility} 
                            class="toggle-password-btn"
                            title={showNewPassword ? "Скрыть пароль" : "Показать пароль"}
                        >
                            <img 
                                src={showNewPassword ? HideIcon : ShowIcon} 
                                alt={showNewPassword ? "Скрыть" : "Показать"} 
                                class="icon"
                            />
                        </button>
                    </div>
                </div>
            </div>
            
            <div class="modal-footer">
                <button class="btn-secondary" on:click={closeAddModal}>Отмена</button>
                <button 
                    on:click={addNewPassword} 
                    class="btn-primary"
                    disabled={addingPassword}
                >
                    {#if addingPassword}
                        <div class="spinner small-spinner"></div> Добавление...
                    {:else}
                        Добавить пароль
                    {/if}
                </button>
            </div>
        </div>
    </div>
{/if}

{#if showDeleteModal}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
     <div class="modal-overlay" on:click={closeDeleteModal}>
        <div class="modal-content" on:click|stopPropagation>
            <div class="modal-header">
                <h2>Подтверждение удаления</h2>
                <button class="modal-close" on:click={closeDeleteModal}>×</button>
            </div>
            
            <div class="modal-body">
                <div style="text-align: center; padding: 1.5rem 0;">
                    <div style="font-size: 3rem; margin-bottom: 1rem; color: var(--ctp-peach);">⚠️</div>
                    <p style="font-size: 1.1rem; margin-bottom: 0.5rem;">
                        Вы уверены, что хотите удалить запись для 
                        <strong style="color: var(--ctp-text);">{serviceToDelete?.site}</strong>?
                    </p>
                    <p style="color: var(--ctp-red); font-weight: 500; margin-top: 0.5rem;">
                        Это действие нельзя отменить
                    </p>
                </div>
            </div>
            
            <div class="modal-footer">
                <button class="btn-secondary" on:click={closeDeleteModal}>
                    Отмена
                </button>
                <button 
                    on:click={confirmDelete} 
                    class="btn-primary"
                    style="background-color: var(--ctp-red);"
                >
                    Удалить
                </button>
            </div>
        </div>
    </div>
{/if}

<style>
   .main-interface {
        height: 100vh;
        overflow: hidden;
        display: flex;
        flex-direction: column;
        background-color: var(--ctp-base);
        color: var(--ctp-text);
    }

    .content-layout {
        display: flex;
        flex: 1;
        overflow: hidden;
        width: 100%;
        height: calc(100vh - 80px);
        height: calc(100vh - 80px);
    }

    header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        padding: 1.5rem 2rem;
        background-color: var(--ctp-mantle);
        border-bottom: 1px solid var(--ctp-surface0);
    }

    .header-actions {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: flex-end;
        gap: 0.75rem;
    }

    .lock-timer {
        padding: 0.45rem 0.75rem;
        color: var(--ctp-subtext1);
        background: var(--ctp-surface0);
        border: 1px solid var(--ctp-overlay0);
        border-radius: 8px;
        font-family: monospace;
        font-size: 0.85rem;
        white-space: nowrap;
    }

    .settings-open-btn {
        display: inline-flex;
        align-items: center;
        gap: 0.45rem;
        padding: 0.55rem 0.9rem;
        color: var(--ctp-text);
        background: var(--ctp-surface0);
        border: 1px solid var(--ctp-overlay0);
        border-radius: 8px;
        cursor: pointer;
        font-family: inherit;
        font-size: 0.9rem;
    }

    .settings-open-btn:hover {
        background: var(--ctp-surface1);
    }

    .file-indicator {
        background-color: var(--ctp-surface0);
        padding: 0.4rem 1rem;
        border-radius: 20px;
        font-size: 0.9rem;
        color: var(--ctp-subtext1);
    }

    .logout-btn {
        padding: 0.6rem 1.2rem;
        background-color: var(--ctp-red);
        color: var(--ctp-base);
        border: none;
        border-radius: 8px;
        cursor: pointer;
        font-family: inherit;
        font-weight: 500;
        transition: all 0.2s ease;
    }

    .logout-btn:hover {
        background-color: var(--ctp-maroon);
        transform: translateY(-1px);
        box-shadow: 0 4px 8px color-mix(in srgb, var(--ctp-crust) 15%, transparent);
    }

    /* Sidebar */
    .sidebar {
        width: 250px;
        background-color: var(--ctp-mantle);
        border-right: 1px solid var(--ctp-surface0);
        padding: 1.5rem;
        display: flex;
        flex-direction: column;
        justify-content: space-between;
    }

    .nav-section h3 {
        margin: 0 0 1rem 0;
        font-size: 0.9rem;
        color: var(--ctp-subtext1);
        text-transform: uppercase;
        letter-spacing: 0.5px;
    }

    .nav-items {
        display: flex;
        flex-direction: column;
        gap: 0.5rem;
    }

    .nav-item {
        display: flex;
        align-items: center;
        gap: 0.75rem;
        padding: 0.75rem 1rem;
        background: none;
        border: none;
        border-radius: 8px;
        color: var(--ctp-subtext1);
        cursor: pointer;
        transition: all 0.2s ease;
        font-family: inherit;
        font-size: 1rem;
        text-align: left;
    }

    .nav-item:hover {
        background-color: var(--ctp-surface0);
        color: var(--ctp-text);
    }

    .nav-item-active {
        background-color: var(--ctp-blue);
        color: var(--ctp-base) !important;
    }

    .nav-icon {
        font-size: 1.2rem;
        width: 24px;
        text-align: center;
    }

    .sidebar-footer {
        margin-top: auto;
    }

    .stats {
        display: flex;
        align-items: center;
        gap: 0.5rem;
        padding: 1rem;
        background-color: var(--ctp-surface0);
        border-radius: 8px;
        font-size: 0.9rem;
        color: var(--ctp-subtext1);
    }

    .stat-count {
        font-weight: bold;
        color: var(--ctp-blue);
        font-size: 1.1rem;
    }

    /* Main Content */
    .main-content {
        flex: 1;
        padding: 2rem;
        overflow-y: auto;
        background-color: var(--ctp-base);
    }

    .content-header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        margin-bottom: 2rem;
    }

    .content-header h2 {
        margin: 0;
        color: var(--ctp-text);
        font-size: 1.5rem;
    }

    .content-actions {
        display: flex;
        align-items: center;
        justify-content: flex-end;
        flex-wrap: wrap;
        gap: 0.5rem;
    }

    .search-field {
        position: relative;
        display: flex;
        align-items: center;
        width: min(32vw, 320px);
        min-width: 220px;
    }

    .search-field input {
        width: 100%;
        padding: 0.65rem 4rem 0.65rem 2.4rem;
        color: var(--ctp-text);
        background: var(--ctp-surface0);
        border: 1px solid var(--ctp-overlay0);
        border-radius: 8px;
        outline: none;
        font: inherit;
        transition: border-color 0.2s ease, box-shadow 0.2s ease;
    }

    .search-field input:focus {
        border-color: var(--ctp-blue);
        box-shadow: 0 0 0 3px color-mix(in srgb, var(--ctp-blue) 18%, transparent);
    }

    .search-icon {
        position: absolute;
        left: 0.75rem;
        pointer-events: none;
        opacity: 0.75;
    }

    .search-field .small-spinner {
        position: absolute;
        right: 2rem;
    }

    .search-clear {
        position: absolute;
        right: 0.4rem;
        display: flex;
        align-items: center;
        justify-content: center;
        width: 24px;
        height: 24px;
        padding: 0;
        color: var(--ctp-subtext1);
        background: var(--ctp-surface1);
        border: none;
        border-radius: 5px;
        cursor: pointer;
        font-size: 1.1rem;
        line-height: 1;
    }

    .search-clear:hover {
        color: var(--ctp-text);
        background: var(--ctp-surface2);
    }

    .search-results {
        color: var(--ctp-subtext0);
        font-size: 0.85rem;
        white-space: nowrap;
    }

    .empty-search {
        grid-column: 1 / -1;
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: 0.75rem;
        padding: 3rem 1.5rem;
        color: var(--ctp-subtext0);
        background: var(--ctp-mantle);
        border: 1px dashed var(--ctp-overlay0);
        border-radius: 12px;
        text-align: center;
    }

    .empty-search .icon {
        width: 32px;
        height: 32px;
        opacity: 0.6;
    }

    .empty-search p {
        margin: 0;
        color: var(--ctp-text);
        font-weight: 500;
    }

    .empty-search span {
        font-size: 0.9rem;
    }

    /* Cards Grid */
    .cards-grid {
        display: grid;
        grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
        gap: 1.5rem;
        align-items: start;
    }

    .add-card {
        background-color: var(--ctp-mantle);
        border: 2px dashed var(--ctp-overlay0);
        border-radius: 12px;
        padding: 2rem;
        cursor: pointer;
        transition: all 0.3s ease;
        display: flex;
        align-items: center;
        justify-content: center;
        min-height: 180px;
    }

    .add-card:hover {
        border-color: var(--ctp-blue);
        background-color: var(--ctp-surface0);
        transform: translateY(-2px);
        box-shadow: 0 4px 12px color-mix(in srgb, var(--ctp-crust) 10%, transparent);
    }

    .add-card-content {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: 1rem;
        color: var(--ctp-subtext1);
    }

    .add-icon {
        width: 48px;
        height: 48px;
        background-color: var(--ctp-surface0);
        border-radius: 50%;
        display: flex;
        align-items: center;
        justify-content: center;
        transition: all 0.2s ease;
    }

    .add-card:hover .add-icon {
        background-color: var(--ctp-blue);
    }

    .add-icon img {
        width: 24px;
        height: 24px;
        filter: brightness(0.8);
    }

    .add-card:hover .add-icon img {
        filter: brightness(1);
    }

    .add-text {
        font-weight: 500;
        font-size: 1.1rem;
    }

    .password-card {
        background-color: var(--ctp-mantle);
        border-radius: 12px;
        overflow: hidden;
        box-shadow: 0 4px 6px color-mix(in srgb, var(--ctp-crust) 5%, transparent);
        transition: all 0.3s ease;
        display: flex;
        flex-direction: column;
        min-height: 180px;
    }

    .password-card:hover {
        transform: translateY(-2px);
        box-shadow: 0 6px 12px color-mix(in srgb, var(--ctp-crust) 10%, transparent);
    }

    .card-header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        padding: 1.25rem;
        background-color: var(--ctp-surface0);
        border-bottom: 1px solid var(--ctp-surface1);
    }
    

    .text-container {
        max-width: 100%;
        overflow: hidden;
        position: relative;
        cursor: pointer;
        transition: all 0.3s ease;
        
    }

    .site-name-container, .login-container {
        max-width: 180px;
    }

    .site-name, .login {
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
        transition: all 0.4s ease;
        display: block;
        width: fit-content;
        user-select: none;
        -webkit-user-select: none;
        min-width: 100%;
    }

    /* Плавная анимация прокрутки только для длинных текстов */
    .text-container.long-text:hover .site-name,
    .text-container.long-text:hover .login {
        animation: smoothScroll 10s linear infinite;
        text-overflow: unset;
        cursor: pointer;
    }

    .fade-overlay {
        position: absolute;
        top: 0;
        right: 0;
        bottom: 0;
        width: 30px;
        background: linear-gradient(
            to right,
            transparent,
            var(--ctp-surface0) 95%
        );
        pointer-events: none;
        opacity: 1;
        transition: opacity 0.2s ease;
        z-index: 2;
    }

        /* Скрываем градиент при наведении на контейнер */
    .text-container.long-text:hover .fade-overlay {
        opacity: 0;
    }

    /* На мобильных устройствах (где нет hover) — оставляем градиент видимым */
    @media (hover: none) and (pointer: coarse) {
        .fade-overlay {
            opacity: 1 !important;
        }
        .text-container.long-text:hover .fade-overlay {
            opacity: 1 !important;
        }
    }

    /* Улучшенная плавная анимация прокрутки */
    @keyframes smoothScroll {
        0% {
            transform: translateX(0);
        }
        5% {
            transform: translateX(0);
        }
        45% {
            transform: translateX(calc(-100% + 180px));
        }
        55% {
            transform: translateX(calc(-100% + 180px));
        }
        95% {
            transform: translateX(0);
        }
        100% {
            transform: translateX(0);
        }
    }

    /* Для мобильных устройств отключаем анимацию */
    @media (max-width: 768px) {
        .text-container.long-text:hover .site-name,
        .text-container.long-text:hover .login {
            animation: none;
            white-space: normal;
            overflow: visible;
        }
        
        .site-name-container, .login-container {
            max-width: none;
        }
    }

    .site-info {
        display: flex;
        align-items: center;
        gap: 0.8rem;
    }

    .site-icon {
        width: 40px;
        height: 40px;
        background-color: var(--ctp-surface1);
        border-radius: 10px;
        display: flex;
        align-items: center;
        justify-content: center;
        font-weight: bold;
        color: var(--ctp-text);
        font-size: 1.2rem;
        flex-shrink: 0;
    }

    .site-details {
        display: flex;
        flex-direction: column;
        min-width: 0;
        flex: 1;
        gap: 0.25rem;
    }

    .site-name {
        margin: 0;
        font-size: 1.1rem;
        color: var(--ctp-text);
        font-weight: 600;
    }

    .login {
        margin: 0.25rem 0 0 0;
        font-size: 0.9rem;
        color: var(--ctp-subtext1);
        font-weight: 400;
    }

    .card-actions {
        display: flex;
        gap: 0.25rem;
    }

    .icon-btn {
        background: none;
        border: none;
        cursor: pointer;
        padding: 0.5rem;
        border-radius: 6px;
        color: var(--ctp-subtext1);
        display: flex;
        align-items: center;
        justify-content: center;
        transition: all 0.2s ease;
    }

    .icon-btn:hover {
        background-color: var(--ctp-surface1);
        color: var(--ctp-text);
    }

    .view-btn:hover {
        color: var(--ctp-mauve);
    }

    .copy-btn:hover {
        color: var(--ctp-green);
    }

    .delete-btn:hover {
        color: var(--ctp-red);
    }

    .refresh-btn:hover {
        color: var(--ctp-blue);
    }

    .card-body {
        padding: 1.25rem;
        flex-grow: 1;
        display: flex;
        align-items: center;
    }

    .password-row {
        display: flex;
        align-items: center;
        justify-content: space-between;
        width: 100%;
    }

    .password-display {
        flex-grow: 1;
        overflow: hidden;
        min-height: 24px;
        display: flex;
        align-items: center;
    }

    .password-text {
        font-family: monospace;
        font-size: 0.95rem;
        color: var(--ctp-text);
        word-break: break-all;
    }

    .password-masked {
        font-family: monospace;
        font-size: 1.2rem;
        color: var(--ctp-overlay2);
        letter-spacing: 3px;
    }

    .password-actions {
        display: flex;
        gap: 0.5rem;
        margin-left: 0.8rem;
        flex-shrink: 0;
    }

    .empty-section {
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        height: 60vh;
        text-align: center;
        color: var(--ctp-subtext1);
    }

    .empty-icon {
        font-size: 4rem;
        margin-bottom: 1.5rem;
        opacity: 0.5;
    }

    .empty-section h2 {
        margin-bottom: 1rem;
        color: var(--ctp-text);
    }

    .modal-overlay {
        position: fixed;
        top: 0;
        left: 0;
        right: 0;
        bottom: 0;
        background-color: color-mix(in srgb, var(--ctp-crust) 60%, transparent);
        display: flex;
        align-items: center;
        justify-content: center;
        z-index: 1000;
        backdrop-filter: blur(4px);
    }

    .modal-content {
        background-color: var(--ctp-mantle);
        border-radius: 12px;
        width: 90%;
        max-width: 500px;
        max-height: 90vh;
        overflow-y: auto;
        box-shadow: 0 20px 40px color-mix(in srgb, var(--ctp-crust) 30%, transparent);
    }

    .modal-header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        padding: 1.5rem;
        border-bottom: 1px solid var(--ctp-surface0);
    }

    .modal-header h2 {
        margin: 0;
        color: var(--ctp-text);
    }

    .modal-close {
        background: none;
        border: none;
        font-size: 1.5rem;
        cursor: pointer;
        color: var(--ctp-subtext1);
        padding: 0;
        width: 32px;
        height: 32px;
        border-radius: 4px;
        display: flex;
        align-items: center;
        justify-content: center;
    }

    .modal-close:hover {
        background-color: var(--ctp-surface0);
        color: var(--ctp-text);
    }

    .modal-body {
        padding: 1.5rem;
    }

    .modal-footer {
        display: flex;
        gap: 1rem;
        justify-content: flex-end;
        padding: 1.5rem;
        border-top: 1px solid var(--ctp-surface0);
    }

    .btn-primary {
        padding: 0.75rem 1.5rem;
        background-color: var(--ctp-blue);
        color: var(--ctp-base);
        border: none;
        border-radius: 8px;
        cursor: pointer;
        font-family: inherit;
        font-weight: 500;
        transition: all 0.2s ease;
        display: flex;
        align-items: center;
        gap: 0.5rem;
    }

    .btn-primary:hover:not(:disabled) {
        background-color: var(--ctp-lavender);
        transform: translateY(-1px);
    }

    .btn-primary:disabled {
        opacity: 0.6;
        cursor: not-allowed;
        transform: none;
    }

    .btn-secondary {
        padding: 0.75rem 1.5rem;
        background-color: var(--ctp-surface0);
        color: var(--ctp-text);
        border: none;
        border-radius: 8px;
        cursor: pointer;
        font-family: inherit;
        font-weight: 500;
        transition: all 0.2s ease;
    }

    .btn-secondary:hover {
        background-color: var(--ctp-surface1);
    }

    /* Form Styles */
    .form-group {
        margin-bottom: 1.5rem;
    }

    label {
        display: block;
        margin-bottom: 0.5rem;
        color: var(--ctp-subtext1);
        font-weight: 500;
    }

    .input-field {
        width: 100%;
        border-radius: 8px;
        border: 1px solid var(--ctp-overlay0);
        padding: 0.8rem 1rem;
        font-size: 1rem;
        font-weight: 500;
        font-family: inherit;
        color: var(--ctp-text);
        background-color: var(--ctp-surface0);
        transition: all 0.25s;
        box-sizing: border-box;
        appearance: none;
    }

    .input-field:focus {
        outline: none;
        border-color: var(--ctp-blue);
        box-shadow: 0 0 0 2px color-mix(in srgb, var(--ctp-blue) 20%, transparent);
    }

    .input-with-icon {
        position: relative;
    }

    .input-icon {
        position: absolute;
        left: 10px;
        top: 50%;
        transform: translateY(-50%);
        width: 20px;
        height: 20px;
        filter: brightness(0.8);
    }

    .input-with-icon .input-field {
        padding-left: 40px;
    }

    .password-wrapper {
        position: relative;
        display: flex;
        align-items: center;
    }

    .password-wrapper .input-field {
        padding-right: 45px;
    }

    .toggle-password-btn {
        position: absolute;
        right: 10px;
        top: 50%;
        transform: translateY(-50%);
        background: none;
        border: none;
        cursor: pointer;
        padding: 5px;
        border-radius: 4px;
        display: flex;
        align-items: center;
        justify-content: center;
        color: var(--ctp-subtext0);
        transition: all 0.2s ease;
    }

    .toggle-password-btn:hover {
        background-color: var(--ctp-surface1);
        color: var(--ctp-text);
    }

    .icon {
        width: 20px;
        height: 20px;
        object-fit: contain;
    }

    .global-error {
        position: fixed;
        top: 1rem;
        left: 50%;
        transform: translateX(-50%);
        max-width: calc(100% - 2rem);
        width: max-content;
        padding: 0.75rem 1.5rem;
        color: var(--ctp-red);
        background-color: color-mix(in srgb, var(--ctp-red) 10%, transparent);
        border-radius: 12px;
        font-size: 0.95rem;
        font-weight: 500;
        border-left: 4px solid var(--ctp-red);
        box-shadow: 0 4px 12px color-mix(in srgb, var(--ctp-crust) 10%, transparent);
        animation: fadeIn 0.3s ease, slideDown 0.2s ease 0.3s forwards;
        z-index: 1000;
        backdrop-filter: blur(4px);
        transition: all 0.2s ease;
        cursor: pointer;
        text-align: center;
        user-select: none;
    }

    .global-copied {
        position: fixed;
        top: 1rem;
        left: 50%;
        transform: translateX(-50%);
        max-width: calc(100% - 2rem);
        width: max-content;
        padding: 0.75rem 1.5rem;
        color: var(--ctp-green);
        background-color: color-mix(in srgb, var(--ctp-green) 10%, transparent);
        border-radius: 12px;
        font-size: 0.95rem;
        font-weight: 500;
        border-left: 4px solid var(--ctp-green);
        box-shadow: 0 4px 12px color-mix(in srgb, var(--ctp-crust) 10%, transparent);
        animation: fadeIn 0.3s ease, slideDown 0.2s ease 0.3s forwards;
        z-index: 1000;
        backdrop-filter: blur(4px);
        transition: all 0.2s ease;
        cursor: pointer;
        text-align: center;
        user-select: none;
    }

    @keyframes fadeIn {
        from { 
            opacity: 0; 
            transform: translate(-50%, -10px);
        }
        to { 
            opacity: 1; 
            transform: translate(-50%, 0);
        }
    }

    @keyframes slideDown {
        from { margin-top: -10px; }
        to { margin-top: 0; }
    }

    .global-error:hover,
    .global-copied:hover {
        box-shadow: 0 6px 16px color-mix(in srgb, var(--ctp-crust) 30%, transparent);
        transform: translateX(-50%) scale(1.02);
    }

    /* Spinner */
    .spinner {
        width: 32px;
        height: 32px;
        border: 3px solid transparent;
        border-top: 3px solid var(--ctp-blue);
        border-radius: 50%;
        animation: spin 1s linear infinite;
    }

    .small-spinner {
        width: 16px;
        height: 16px;
        border-width: 2px;
    }

    @keyframes spin {
        0% { transform: rotate(0deg); }
        100% { transform: rotate(360deg); }
    }

    /* Responsive */
    @media (max-width: 768px) {
        .content-layout {
            flex-direction: column;
        }
        
        .sidebar {
            width: 100%;
            border-right: none;
            border-bottom: 1px solid var(--ctp-surface0);
        }
        
        /* Стили для иконок навигации */
        .nav-icon {
            width: 20px;
            height: 20px;
            object-fit: contain;
            filter: brightness(0.8);
            transition: all 0.2s ease;
        }

        .nav-item-active .nav-icon {
            filter: brightness(1);
        }

        .nav-item {
            display: flex;
            align-items: center;
            gap: 0.75rem;
            padding: 0.75rem 1rem;
            background: none;
            border: none;
            border-radius: 8px;
            color: var(--ctp-subtext1);
            cursor: pointer;
            transition: all 0.2s ease;
            font-family: inherit;
            font-size: 1rem;
            text-align: left;
        }

        .nav-item:hover .nav-icon {
            filter: brightness(1);
            transform: scale(1.05);
        }

        .nav-item-active {
            background-color: var(--ctp-blue);
            color: var(--ctp-base) !important;
        }

        .nav-item-active .nav-icon {
            filter: brightness(1);
        }
        
        .content-header {
            align-items: flex-start;
            flex-direction: column;
            gap: 1rem;
        }

        .content-actions {
            width: 100%;
            justify-content: flex-start;
        }

        .search-field {
            flex: 1;
            width: 100%;
            min-width: 0;
        }

        .cards-grid {
            grid-template-columns: 1fr;
        }
        
        .main-content {
            padding: 1rem;
        }
        
        header {
            padding: 1rem;
        }
    }
</style>