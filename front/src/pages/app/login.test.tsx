import { act } from 'react';
import { AxiosError, AxiosHeaders } from 'axios';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { post, authGet, get } = vi.hoisted(() => ({ post: vi.fn(), authGet: vi.fn(), get: vi.fn() }));
vi.mock('axios', async (orig) => {
  const actual: any = await orig();
  return { ...actual, default: { ...actual.default, create: () => ({ post, get: authGet }) } };
});

vi.mock('@/services/http', () => ({
  default: { get },
  API_BASE: 'http://api',
  TOKEN_KEY: 'aga_token',
  setOnAuthError: vi.fn(),
  setOnUnauthorized: vi.fn(),
}));

import me from '@/services/me';
import LoginPage from './login';
import { button, field, render, type } from '@/test/render';

const httpError = (status: number) =>
  new AxiosError('fail', String(status), undefined, undefined, {
    status,
    statusText: '',
    headers: {},
    config: { headers: new AxiosHeaders() },
    data: null,
  });
const config = (extra: object) => ({ data: { local_enabled: true, sso_enabled: false, ...extra } });

let box: HTMLElement;

async function open() {
  await me.init();
  box = render(<LoginPage />).container;
}

async function create(login: string, password: string, repeat = password) {
  type(field(box, 'Логин'), login);
  type(field(box, 'Пароль'), password);
  type(field(box, 'Пароль ещё раз'), repeat);
  await act(async () => {
    box.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
  });
}

describe('страница входа: первый админ', () => {
  beforeEach(() => {
    localStorage.clear();
    post.mockReset();
    get.mockReset().mockRejectedValue(httpError(401));
    authGet.mockReset().mockResolvedValue(config({ needs_admin: true }));
  });

  it('в ага без учёток вместо входа открывается форма создания первого админа', async () => {
    await open();
    expect(me.show_login).toBe(true);
    expect(button(box, 'Создать админа')).toBeDefined();
    expect(button(box, 'Войти')).toBeUndefined();
  });

  it('созданный первый админ сразу оказывается внутри', async () => {
    await open();
    post.mockResolvedValue({ data: { access_token: 't', refresh_token: 'r' } });
    get.mockResolvedValue({ data: { id: 1, name: 'root', kind: 'human', is_super_user: true } });
    await create(' root ', 'root-pass');
    expect(post).toHaveBeenCalledWith('/auth/first-admin', { username: 'root', password: 'root-pass' });
    expect(me.show_login).toBe(false);
    expect(me.is_admin).toBe(true);
    expect(localStorage.getItem('aga_token')).toBe('t');
  });

  it('опечатка в повторе пароля или пробел в логине первого админа видны сразу, в ядро не уходят', async () => {
    await open();
    await create('root', 'root-pass', 'root-pas');
    expect(box.textContent).toContain('Пароли не совпадают');
    await create('ro ot', 'root-pass');
    expect(box.textContent).toContain('без пробелов');
    expect(post).not.toHaveBeenCalled();
  });

  it('когда учётка для входа уже есть, первого админа создать нельзя', async () => {
    await open();
    // Пока форма была открыта, админа создал кто-то другой.
    post.mockRejectedValue(httpError(409));
    authGet.mockResolvedValue(config({ needs_admin: false }));
    await create('late', 'late-pass');
    expect(button(box, 'Создать админа')).toBeUndefined();
    expect(button(box, 'Войти')).toBeDefined();
    expect(box.textContent).toContain('Админа уже создали');
  });

  it('имя первого админа занято ботом — форма остаётся, причина видна', async () => {
    await open();
    post.mockRejectedValue(httpError(409));
    await create('coder', 'coder-pass');
    expect(box.textContent).toContain('Это имя уже занято');
    expect(button(box, 'Создать админа')).toBeDefined();
  });

  it('при включённом Keycloak создание первого админа не предлагается', async () => {
    authGet.mockResolvedValue(config({ sso_enabled: true, needs_admin: false }));
    await open();
    expect(button(box, 'Создать админа')).toBeUndefined();
    const sso = [...box.querySelectorAll('a')].find((a) => a.textContent === 'Войти через SSO');
    expect(sso?.getAttribute('href')).toBe(me.loginUrl);
  });
});
