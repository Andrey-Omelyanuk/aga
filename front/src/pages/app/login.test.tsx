import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AxiosError, AxiosHeaders } from 'axios';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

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

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const httpError = (status: number) =>
  new AxiosError('fail', String(status), undefined, undefined, {
    status,
    statusText: '',
    headers: {},
    config: { headers: new AxiosHeaders() },
    data: null,
  });
const config = (extra: object) => ({ data: { local_enabled: true, sso_enabled: false, ...extra } });

let root: Root;
let box: HTMLElement;

async function open() {
  await me.init();
  box = document.createElement('div');
  root = createRoot(box);
  act(() => root.render(<LoginPage />));
}

const field = (label: string) => box.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`);
const button = (label: string) => [...box.querySelectorAll('button')].find((b) => b.textContent === label);

function type(label: string, value: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field(label)!, value);
    field(label)!.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

async function create(login: string, password: string, repeat = password) {
  type('Логин', login);
  type('Пароль', password);
  type('Пароль ещё раз', repeat);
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
  afterEach(() => act(() => root.unmount()));

  it('в ага без учёток вместо входа открывается форма создания первого админа', async () => {
    await open();
    expect(me.show_login).toBe(true);
    expect(button('Создать админа')).toBeDefined();
    expect(button('Войти')).toBeUndefined();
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
    expect(button('Создать админа')).toBeUndefined();
    expect(button('Войти')).toBeDefined();
    expect(box.textContent).toContain('Админа уже создали');
  });

  it('имя первого админа занято ботом — форма остаётся, причина видна', async () => {
    await open();
    post.mockRejectedValue(httpError(409));
    await create('coder', 'coder-pass');
    expect(box.textContent).toContain('Это имя уже занято');
    expect(button('Создать админа')).toBeDefined();
  });

  it('при включённом Keycloak создание первого админа не предлагается', async () => {
    authGet.mockResolvedValue(config({ sso_enabled: true, needs_admin: false }));
    await open();
    expect(button('Создать админа')).toBeUndefined();
    const sso = [...box.querySelectorAll('a')].find((a) => a.textContent === 'Войти через SSO');
    expect(sso?.getAttribute('href')).toBe(me.loginUrl);
  });
});
