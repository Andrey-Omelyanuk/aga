import { describe, expect, it, vi, beforeEach } from 'vitest';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), put: vi.fn(), delete: vi.fn() },
  API_BASE: 'http://api.test',
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectEnv } from './ProjectEnv';
import en from '@/i18n/locales/en.json';
import ru from '@/i18n/locales/ru.json';
import { button, field, openTechDetails, press, renderLoaded, techDetails, type } from '@/test/render';

const at = '2026-12-20T10:00:00Z';
let vars: unknown[];
let stations: unknown[];

/** Секреты задаёт только админ: кто их задаёт, тот и админ. */
const render = (canSetVariables: boolean, canSetSecrets: boolean) =>
  renderLoaded(
    <ProjectEnv
      projectId={1}
      canSetVariables={canSetVariables}
      canSetSecrets={canSetSecrets}
      isAdmin={canSetSecrets}
    />,
  );

const row = (name: string) => document.querySelector<HTMLElement>(`[data-testid="project-var-${name}"]`)!;
describe('ProjectEnv', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vars = [
      { name: 'API_URL', value: 'https://api', is_secret: false, updated_by: 'alice', updated_at: at },
      { name: 'DB_PASSWORD', value: null, is_secret: true, updated_by: 'bob', updated_at: at },
    ];
    stations = [];
    vi.mocked(http.get).mockImplementation(async (url: string) => ({
      data: url.endsWith('/env-stations') ? stations : vars,
    }));
    vi.mocked(http.put).mockResolvedValue({ data: { notice: 'sent' } });
    vi.mocked(http.delete).mockResolvedValue({ data: { notice: 'sent' } });
  });

  it('участник видит переменные и авторов правок, у секрета — только имя, правки нет', async () => {
    const { container } = await render(false, false);
    expect(row('API_URL').textContent).toContain('https://api');
    expect(row('API_URL').textContent).toContain('@alice');
    expect(row('DB_PASSWORD').textContent).toContain('projects.secret');
    expect(container.querySelector('input, textarea, button')).toBeNull();
  });

  it('значение секрета админ видит только по кнопке «Показать»', async () => {
    vars = [{ name: 'TOKEN', value: 's3cr3t', is_secret: true, updated_by: 'bob', updated_at: at }];
    await render(true, true);
    expect(row('TOKEN').textContent).not.toContain('s3cr3t');
    await press(row('TOKEN'), 'projects.showValue');
    expect(row('TOKEN').textContent).toContain('s3cr3t');
    await press(row('TOKEN'), 'projects.hideValue');
    expect(row('TOKEN').textContent).not.toContain('s3cr3t');
  });

  it('член команды задаёт, меняет и удаляет переменную, но не секрет', async () => {
    const { container } = await render(true, false);
    expect(button(container, 'projects.setSecret')).toBeUndefined();
    expect(row('DB_PASSWORD').querySelector('button')).toBeNull();

    type(field(document, 'projects.setVariable: projects.varName'), 'PEM');
    type(field<HTMLTextAreaElement>(document, 'projects.setVariable: projects.varValue'), 'a\nb');
    await press(container, 'projects.setVariable');
    expect(http.put).toHaveBeenCalledWith('/projects/1/env/PEM', { value: 'a\nb' });

    await press(row('API_URL'), 'projects.changeValue');
    const value = field<HTMLTextAreaElement>(document, 'API_URL: projects.varValue');
    expect(value.value).toBe('https://api');
    type(value, 'https://api2');
    await press(row('API_URL'), 'common.save');
    expect(http.put).toHaveBeenCalledWith('/projects/1/env/API_URL', { value: 'https://api2' });

    await press(row('API_URL'), 'common.delete');
    expect(http.delete).not.toHaveBeenCalled();
    await press(document, 'common.delete');
    expect(http.delete).toHaveBeenCalledWith('/projects/1/env/API_URL');
  });

  it('админ задаёт секрет; при замене прежнее значение на экран не выводится', async () => {
    vars = [{ name: 'TOKEN', value: 'old', is_secret: true, updated_by: 'bob', updated_at: at }];
    const { container } = await render(true, true);
    type(field(document, 'projects.setSecret: projects.varName'), 'KEY');
    type(field<HTMLTextAreaElement>(document, 'projects.setSecret: projects.varValue'), 's3cr3t');
    await press(container, 'projects.setSecret');
    expect(http.put).toHaveBeenCalledWith('/projects/1/secrets/KEY', { value: 's3cr3t' });
    await press(row('TOKEN'), 'projects.changeValue');
    expect(field<HTMLTextAreaElement>(document, 'TOKEN: projects.varValue').value).toBe('');
  });

  it('причину отказа видно, введённое остаётся', async () => {
    vi.mocked(http.put).mockRejectedValue({ response: { status: 409, data: 'TOKEN — секрет проекта' } });
    const { container } = await render(true, false);
    const name = field(document, 'projects.setVariable: projects.varName');
    type(name, 'TOKEN');
    await press(container, 'projects.setVariable');
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.varError: TOKEN — секрет проекта',
      intent: 'danger',
    });
    expect(name.value).toBe('TOKEN');
  });

  it.each([
    ['no_chat', 'projects.noticeNoChat'],
    ['no_agent', 'projects.noticeNoAgent'],
  ])('агент-админ об изменении не узнает (%s) — страница предупреждает', async (notice, text) => {
    vi.mocked(http.put).mockResolvedValue({ data: { notice } });
    const { container } = await render(true, false);
    expect(container.querySelector('[role="status"]')).toBeNull();
    type(field(document, 'projects.setVariable: projects.varName'), 'MODE');
    await press(container, 'projects.setVariable');
    expect(container.querySelector('[role="status"]')!.textContent).toBe(text);
  });

  it('админ видит, на каких станциях значение прежнее, чужое или уже удалено из проекта', async () => {
    stations = [
      { workstation_id: 1, vars: [{ name: 'API_URL', state: 'stale' }, { name: 'GONE', state: 'deleted' }] },
      { workstation_id: 2, vars: [{ name: 'API_URL', state: 'other_project' }] },
    ];
    const { container } = await render(true, true);
    expect(row('API_URL').textContent).toContain('space-1: projects.onStation.stale');
    expect(row('API_URL').textContent).toContain('space-2: projects.onStation.otherProject');
    expect(container.textContent).toContain('space-1: GONE');
    expect(techDetails(container)).toBeNull();
  });

  it('у переменной участник видит, применена она или ещё нет, без номеров станций', async () => {
    vars = ['SAME', 'CHANGED', 'NEW'].map((name) => ({
      name, value: '1', is_secret: false, updated_by: 'alice', updated_at: at,
    }));
    stations = [
      { workstation_id: 1, vars: [{ name: 'SAME', state: 'current' }, { name: 'CHANGED', state: 'current' }] },
      { workstation_id: 2, vars: [{ name: 'SAME', state: 'current' }, { name: 'CHANGED', state: 'stale' }] },
    ];
    await render(false, false);
    expect(row('SAME').textContent).toContain('projects.applied');
    // Хоть на одной станции прежнее значение или его нет нигде — не применено.
    for (const name of ['CHANGED', 'NEW']) expect(row(name).textContent).toContain('projects.notApplied');
    for (const { name } of vars as { name: string }[]) expect(row(name).textContent).not.toContain('space-');
  });

  it('удалённую переменную, которая ещё действует, участник видит без номеров станций', async () => {
    stations = [1, 2].map((id) => ({ workstation_id: id, vars: [{ name: 'GONE', state: 'deleted' }] }));
    const { container } = await render(false, false);
    const visible = container.textContent!.replace(techDetails(container)!.textContent!, '');
    expect(visible).toContain('projects.leftovers GONE');
    expect(visible.match(/GONE/g)).toHaveLength(1);
    expect(visible).not.toContain('space-');
  });

  it('на каких станциях какое значение, участник видит, раскрыв «Технические детали»', async () => {
    stations = [
      { workstation_id: 1, vars: [{ name: 'API_URL', state: 'stale' }, { name: 'GONE', state: 'deleted' }] },
      { workstation_id: 2, vars: [{ name: 'API_URL', state: 'other_project' }] },
    ];
    const { container } = await render(false, false);
    const details = techDetails(container)!;
    expect(details.open).toBe(false);
    await openTechDetails(container);
    expect(details.open).toBe(true);
    const [apiUrl, , gone] = [...details.querySelectorAll('li')].map((li) => li.textContent);
    expect(apiUrl).toContain('API_URL');
    expect(apiUrl).toContain('space-1: projects.onStation.stale');
    expect(apiUrl).toContain('space-2: projects.onStation.otherProject');
    expect(gone).toContain('space-1: projects.onStation.deleted');
  });

  it('подсказки о переменных не говорят участнику о станциях', () => {
    const keys = [
      'applied', 'notApplied', 'varSaved', 'varDeleted', 'envHint', 'leftovers', 'noticeNoChat', 'noticeNoAgent',
    ] as const;
    for (const key of keys) {
      expect(ru.projects[key]).not.toMatch(/станци|перезапус/i);
      expect(en.projects[key]).not.toMatch(/station|restart/i);
    }
  });

  it('сбой загрузки не выдаётся за «переменных нет»; можно повторить', async () => {
    vi.mocked(http.get).mockRejectedValueOnce(new Error('boom'));
    const { container } = await render(false, false);
    expect(container.textContent).toContain('projects.envLoadError');
    expect(container.textContent).not.toContain('projects.envEmpty');
    await press(container, 'projects.retry');
    expect(row('API_URL').textContent).toContain('https://api');
  });
});
