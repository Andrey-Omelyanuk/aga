import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { post, authGet, get } = vi.hoisted(() => ({
  post: vi.fn(),
  authGet: vi.fn(async () => ({ data: { local_enabled: true, sso_enabled: false } })),
  get: vi.fn(),
}));
vi.mock('axios', async (orig) => {
  const actual: any = await orig();
  return { ...actual, default: { ...actual.default, create: () => ({ post, get: authGet }) } };
});
vi.mock('./http', () => ({
  default: { get },
  API_BASE: 'http://api',
  TOKEN_KEY: 'aga_token',
  setOnAuthError: vi.fn(),
  setOnUnauthorized: vi.fn(),
}));

import { AxiosError, AxiosHeaders } from 'axios';
import i18n from '@/i18n/config';
import preferences from './preferences';
import me, { REFRESH_KEY } from './me';

function httpError(status: number): AxiosError {
  return new AxiosError('fail', String(status), undefined, undefined, {
    status,
    statusText: '',
    headers: {},
    config: { headers: new AxiosHeaders() },
    data: null,
  });
}

describe('me', () => {
  beforeEach(() => {
    localStorage.clear();
    post.mockReset();
    get.mockReset();
    authGet.mockClear();
    authGet.mockResolvedValue({ data: { local_enabled: true, sso_enabled: false } });
  });
  afterEach(() => vi.useRealTimers());

  it('parallel refreshes share one /auth/refresh request', async () => {
    localStorage.setItem(REFRESH_KEY, 'r1');
    let resolve!: (v: unknown) => void;
    post.mockReturnValue(new Promise((r) => (resolve = r)));
    const a = me.refresh();
    const b = me.refresh();
    const c = me.refresh();
    resolve({ data: { access_token: 'fresh', refresh_token: 'r2' } });
    expect(await Promise.all([a, b, c])).toEqual(['fresh', 'fresh', 'fresh']);
    expect(post).toHaveBeenCalledTimes(1);
    expect(localStorage.getItem(REFRESH_KEY)).toBe('r2');
  });

  it('keeps tokens when /users/me fails for a non-auth reason', async () => {
    localStorage.setItem('aga_token', 't');
    localStorage.setItem(REFRESH_KEY, 'r');
    get.mockRejectedValue(httpError(503));
    await me.init();
    expect(localStorage.getItem('aga_token')).toBe('t');
    expect(me.show_login).toBe(false);
  });

  it('applies the preferences and language that come with /users/me', async () => {
    get.mockResolvedValue({ data: { id: 1, name: 'alice', preferences: { lang: 'en', project: 7 } } });
    await me.init();
    expect(preferences.get('project')).toBe(7);
    expect(i18n.language).toBe('en');
    await i18n.changeLanguage('ru');
  });

  it('a user without a saved language keeps the one this browser has', async () => {
    get.mockResolvedValue({ data: { id: 1, name: 'alice', preferences: {} } });
    await me.init();
    expect(i18n.language).toBe('ru');
  });

  it('drops tokens and shows login on 401', async () => {
    localStorage.setItem('aga_token', 't');
    localStorage.setItem(REFRESH_KEY, 'r');
    get.mockRejectedValue(httpError(401));
    await me.init();
    expect(localStorage.getItem('aga_token')).toBeNull();
    expect(me.show_login).toBe(true);
  });
});
