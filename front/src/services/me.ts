import axios, { isAxiosError } from 'axios';
import { makeObservable, observable, runInAction } from 'mobx';
import { waitIsTrue } from 'mobx-model-ui';
import { changeLanguage } from '@/i18n/config';
import preferences from './preferences';
import http, { API_BASE, TOKEN_KEY, setOnAuthError, setOnUnauthorized } from './http';

// Refresh-токен: живёт дольше access-токена и позволяет обновлять его молча
// через /auth/refresh ядра (локальный вход и опциональный SSO).
export const REFRESH_KEY = 'aga_refresh';

// Отдельный клиент для /auth/refresh: без response-интерцептора http.ts, чтобы
// 401 на недействительном refresh-токене не уходил в рекурсивный refresh.
const authHttp = axios.create({ baseURL: API_BASE });

/** Сохранить пару токенов; без refresh-токена прежний — чужой, его убираем. */
function saveTokens(access: string, refresh?: string | null): void {
  localStorage.setItem(TOKEN_KEY, access);
  if (refresh) localStorage.setItem(REFRESH_KEY, refresh);
  else localStorage.removeItem(REFRESH_KEY);
}

function dropTokens(): void {
  localStorage.removeItem(TOKEN_KEY);
  localStorage.removeItem(REFRESH_KEY);
}

export interface MeUser {
  id: number;
  name: string;
  kind: string;
  is_super_user: boolean;
  /** Его настройки (`services/preferences`). */
  preferences?: Record<string, boolean | number | string>;
}

export interface AuthConfig {
  local_enabled: boolean;
  sso_enabled: boolean;
  /** Войти ещё не под кем: первого админа создают на странице входа. */
  needs_admin?: boolean;
}

class Me {
  @observable is_ready = false;
  // Показывать ли экран входа (вход требуется и валидного токена нет).
  @observable show_login = false;
  // Бэкенд пускает анонимов (вход и SSO выключены — локальный режим).
  @observable anonymous = false;
  // Режимы входа, включённые в ядре (GET /auth/config).
  @observable local_enabled = true;
  @observable sso_enabled = false;
  // В aga нет ни одной учётки для входа — вместо входа создают админа.
  @observable needs_admin = false;
  // Текущий пользователь из GET /users/me (null до входа/в анонимном режиме).
  @observable user: MeUser | null = null;
  private refreshTimer: number | null = null;

  constructor() {
    makeObservable(this);
    setOnUnauthorized(() => runInAction(() => (this.show_login = true)));
    setOnAuthError(this.authError);
  }

  // Админ платформы: realm-роль admin (суперпользователь) или локальный режим
  // без SSO (аноним-супер). Только ему ядро даёт менять LLM/MCP и удалять проекты.
  get is_admin(): boolean {
    return this.anonymous || Boolean(this.user?.is_super_user);
  }

  get isAuthenticated(): boolean {
    return Boolean(localStorage.getItem(TOKEN_KEY));
  }

  get loginUrl(): string {
    return `${API_BASE}/auth/login`;
  }

  get logoutUrl(): string {
    return `${API_BASE}/auth/logout`;
  }

  ready = () => waitIsTrue(this, 'is_ready');

  async init(): Promise<void> {
    this.readTokenFromHash();
    let config: AuthConfig | null = null;
    try {
      config = (await authHttp.get('/auth/config')).data;
    } catch {
      // Ядро недоступно/старое — режимы неизвестны, покажем вход при 401.
    }
    // /users/me — и проба доступа, и данные текущего пользователя: 401 без
    // токена → нужен вход; 200 без токена → анонимный режим (вход выключен).
    // Просроченный токен interceptor в http.ts сначала попробует молча обновить.
    let anonymous = false;
    let user: MeUser | null = null;
    let authFailed = false;
    try {
      const { data } = await http.get('/users/me');
      user = data;
      anonymous = !this.isAuthenticated;
    } catch (e) {
      // Токены выбрасываем только при 401 (недействительны и не обновились).
      // Сеть, 5xx, рестарт ядра — не повод разлогинивать: токен ещё годен.
      if (this.isAuthenticated && isAxiosError(e) && e.response?.status === 401) {
        dropTokens();
      }
      authFailed = isAxiosError(e) && e.response?.status === 401;
    }
    runInAction(() => {
      if (config) {
        this.local_enabled = Boolean(config.local_enabled);
        this.sso_enabled = Boolean(config.sso_enabled);
        this.needs_admin = Boolean(config.needs_admin);
      }
      if (user) this.enter(user);
      else this.user = null;
      this.anonymous = anonymous;
      this.show_login =
        !this.isAuthenticated &&
        !anonymous &&
        (authFailed || !config || this.local_enabled || this.sso_enabled);
      this.is_ready = true;
    });
    if (user && this.isAuthenticated) this.scheduleRefresh();
  }

  // Локальный вход по логину/паролю (своя страница входа). Токены сохраняются
  // в localStorage, затем подтягивается текущий пользователь (/users/me).
  async loginLocal(username: string, password: string): Promise<void> {
    await this.startSession('/auth/login', username, password);
  }

  // Создать первого админа пустой aga и сразу войти под ним. Отказ 409 — либо
  // имя занято, либо админа уже создал кто-то другой: режим входа перечитываем,
  // во втором случае `needs_admin` сбросится и страница покажет обычный вход.
  async createFirstAdmin(username: string, password: string): Promise<void> {
    try {
      await this.startSession('/auth/first-admin', username, password);
    } catch (e) {
      if (isAxiosError(e) && e.response?.status === 409) {
        const { data } = await authHttp.get('/auth/config');
        runInAction(() => (this.needs_admin = Boolean(data.needs_admin)));
      }
      throw e;
    }
  }

  private async startSession(path: string, username: string, password: string): Promise<void> {
    const { data } = await authHttp.post(path, { username, password });
    const token = data?.access_token;
    if (typeof token !== 'string') throw new Error('no token');
    saveTokens(token, data.refresh_token);
    const { data: user } = await http.get('/users/me');
    runInAction(() => {
      this.enter(user);
      this.anonymous = false;
      this.show_login = false;
      this.needs_admin = false;
    });
    this.scheduleRefresh();
  }

  /** Вошёл этот человек: вместе с ним — его настройки и язык. */
  private enter(user: MeUser): void {
    this.user = user;
    preferences.load(user.preferences);
    const lang = preferences.get<string>('lang');
    if (lang) changeLanguage(lang);
  }

  // Стрелочная функция: передаётся как onClick={me.logout} — без привязки
  // this обычный метод падал бы, и выход не срабатывал.
  logout = (): void => {
    // Удаляем токены и уходим на /auth/logout ядра: оно сбрасывает HttpOnly-куку
    // aga_token и редиректит на end-session Keycloak (если настроен) → фронт.
    if (this.refreshTimer !== null) window.clearTimeout(this.refreshTimer);
    dropTokens();
    runInAction(() => {
      this.user = null;
      this.show_login = true;
    });
    window.location.href = this.logoutUrl;
  };

  // Обработчик 401 (из http.ts): молча обновляем access-токен по refresh-токену
  // через /auth/refresh ядра. True — новый токен сохранён, запрос повторится.
  private authError = async (): Promise<boolean> =>
    this.isAuthenticated && Boolean(await this.refresh());

  // Идущее обновление: одновременные 401 (старт страницы шлёт несколько
  // запросов) ждут один запрос /auth/refresh, а не тратят refresh-токен
  // параллельно (Keycloak с ротацией принял бы только первый).
  private refreshing: Promise<string | null> | null = null;

  // Обновление токена: ядро меняет refresh-токен на свежую пару у Keycloak
  // (grant_type=refresh_token), здесь они сохраняются. Возвращает новый
  // access-токен или null.
  // Кросс-сайтовые куки и silent-iframe не участвуют — браузерная блокировка
  // third-party cookies на обновление не влияет.
  refresh(): Promise<string | null> {
    if (!this.refreshing) {
      this.refreshing = this.doRefresh().finally(() => {
        this.refreshing = null;
      });
    }
    return this.refreshing;
  }

  private async doRefresh(): Promise<string | null> {
    const refreshToken = localStorage.getItem(REFRESH_KEY);
    if (!refreshToken) return null;
    try {
      const { data } = await authHttp.post('/auth/refresh', { refresh_token: refreshToken });
      const token = data?.access_token;
      if (typeof token === 'string') {
        // Новый refresh-токен ядро отдаёт не всегда — тогда годен прежний.
        saveTokens(token, data.refresh_token ?? refreshToken);
        return token;
      }
    } catch {
      // Недействительный/истёкший refresh-токен — нужен повторный вход.
    }
    return null;
  }

  // Плановое обновление до истечения токена (за 30 секунд), чтобы 401 не
  // прерывал работу. После успешного обновления — перепланирование по exp.
  private scheduleRefresh(): void {
    if (this.refreshTimer !== null) window.clearTimeout(this.refreshTimer);
    const token = localStorage.getItem(TOKEN_KEY);
    if (!token) return;
    const expMs = tokenExpiryMs(token);
    const delay = Math.max(0, expMs - Date.now() - 30_000);
    if (delay <= 0) return;
    this.refreshTimer = window.setTimeout(() => {
      void this.refresh().then((fresh) => {
        if (fresh) this.scheduleRefresh();
      });
    }, delay);
  }

  private readTokenFromHash(): void {
    const params = new URLSearchParams(location.hash.replace(/^#/, ''));
    const token = params.get('token');
    if (!token) return;
    // Refresh-токен (второй параметр фрагмента) нужен для молчаливого
    // обновления access-токена после входа.
    saveTokens(token, params.get('refresh'));
    if (window.history.replaceState) {
      window.history.replaceState(null, '', location.pathname + location.search);
    }
  }
}

const me = new Me();
export default me;

/// Момент истечения JWT (exp в миллисекундах). Разбираем payload без
/// криптографии — нужен только для планирования обновления.
function tokenExpiryMs(token: string): number {
  try {
    const payload = token.split('.')[1] ?? '';
    const json = JSON.parse(atob(payload.replace(/-/g, '+').replace(/_/g, '/')));
    return typeof json.exp === 'number' ? json.exp * 1000 : 0;
  } catch {
    return 0;
  }
}