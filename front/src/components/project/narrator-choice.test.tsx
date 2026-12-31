import { act } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { LlmList } from './LlmList';
import { llmApi, type Llm, type NarratorVoices } from '@/models/project';
import { click, renderLoaded, type } from '@/test/render';

const LOCAL: NarratorVoices = {
  voices: [
    { id: 'xenia', name: 'Ксения', group: 'Silero', noncommercial: true },
    { id: 'aidar', name: 'Айдар', group: 'Silero', noncommercial: true },
    { id: 'F1', name: 'Женский 1', group: 'Supertonic', noncommercial: false },
  ],
  chosen: 'xenia',
};
const OPENAI: NarratorVoices = {
  voices: ['alloy', 'nova'].map((id) => ({ id, name: id, group: null, noncommercial: false })),
  chosen: null,
};

const connections = (voice: string | null = null) =>
  [
    { id: 1, name: 'ollama-local', narrator_voice: null },
    { id: 2, name: 'openai', narrator_voice: voice },
  ] as Llm[];

describe('голос ответов', () => {
  const speaker = { src: '', silent: true, onended: () => {}, play: async () => {}, pause: () => {} };
  const sounding = () => (speaker.silent ? null : speaker.src);
  const setNarrator = vi.spyOn(llmApi, 'setNarrator');
  const preview = vi.spyOn(llmApi, 'previewVoice');
  const offered = vi.spyOn(llmApi, 'narratorVoices');

  beforeEach(() => {
    vi.clearAllMocks();
    Object.assign(speaker, {
      silent: true,
      play: async () => void (speaker.silent = false),
      pause: () => (speaker.silent = true),
    });
    vi.stubGlobal('Audio', function () {
      return speaker;
    });
    let made = 0;
    URL.createObjectURL = (sound) => `blob:${(sound as Blob).type}-${++made}`;
    URL.revokeObjectURL = () => {};
    setNarrator.mockResolvedValue({} as never);
    preview.mockImplementation(async (_, voice) => new Blob(['mp3'], { type: voice }));
    offered.mockImplementation(async (id) => (id === null ? LOCAL : OPENAI));
  });

  const open = async (list = connections(), canEdit = true) =>
    (await renderLoaded(<LlmList connections={list} onChanged={() => {}} canEdit={canEdit} />)).container;
  const labelled = (within: Element, label: string) =>
    within.querySelector<HTMLElement>(`[aria-label="${label}"]`)!;
  const listen = (within: Element, name: string) => click(labelled(within, `chat.playVoice: ${name}`));
  const choose = (within: Element, name: string) => click(labelled(within, `config.chooseVoice: ${name}`));
  const source = (within: Element) => labelled(within, 'config.narratorVoices').querySelector('select')!;
  const names = (within: Element) =>
    [...within.querySelectorAll('[data-testid="voice"]')].map((v) => v.querySelector('button')!.textContent);
  const chosen = (within: Element) =>
    [...within.querySelectorAll('[aria-pressed="true"]')].map((b) => b.getAttribute('aria-label'));

  it('админ пишет текст для пробы и слушает его каждым голосом по нажатию кнопки', async () => {
    const container = await open();
    const text = container.querySelector('textarea')!;
    expect(text.value).toBe('config.previewSample');
    type(text, 'Проверка');
    for (const [name, id] of [['Ксения', 'xenia'], ['Женский 1', 'F1']]) {
      await listen(container, name);
      expect(sounding()).toContain(`blob:${id.toLowerCase()}`);
      expect(preview).toHaveBeenLastCalledWith(null, id, 'Проверка');
    }
    await act(async () => speaker.onended());
    // Второй раз тот же голос сервис не читает, другой текст — читает.
    await listen(container, 'Ксения');
    expect(preview).toHaveBeenCalledTimes(2);
    type(text, 'Другое');
    await click(labelled(container, 'chat.stopVoice: Ксения'));
    expect(sounding()).toBeNull();
    await listen(container, 'Ксения');
    expect(preview).toHaveBeenCalledTimes(3);
    type(text, ' ');
    expect(labelled(container, 'chat.stopVoice: Ксения')).toHaveProperty('disabled', true);
    expect(setNarrator, 'проба ничего не выбирает').not.toHaveBeenCalled();
  });

  it('все голоса сервиса видны кнопками, у некоммерческих это написано', async () => {
    const container = await open();
    expect(names(container)).toEqual(['Ксения', 'Айдар', 'Женский 1']);
    const groups = [...labelled(container, 'config.narratorVoices').querySelectorAll('h4')].map((h) => h.textContent);
    expect(groups).toEqual(['Silero — config.noncommercial', 'Supertonic']);

    await act(async () => type(source(container), '2'));
    expect(offered).toHaveBeenLastCalledWith(2);
    expect(names(container)).toEqual(['alloy', 'nova']);
    await listen(container, 'nova');
    expect(preview).toHaveBeenLastCalledWith(2, 'nova', 'config.previewSample');
    expect(setNarrator, 'подключение само ничего не выбирает').not.toHaveBeenCalled();
  });

  it('выбранный голос отмечен, выбирают и локальный, и голос подключения', async () => {
    const container = await open();
    expect(chosen(container)).toEqual(['config.chooseVoice: Ксения']);
    await choose(container, 'Айдар');
    expect(setNarrator).toHaveBeenLastCalledWith(null, 'aidar');
    expect(chosen(container)).toEqual(['config.chooseVoice: Айдар']);

    await act(async () => type(source(container), '2'));
    expect(chosen(container)).toEqual([]);
    await choose(container, 'nova');
    expect(setNarrator).toHaveBeenLastCalledWith(2, 'nova');
    expect(chosen(container)).toEqual(['config.chooseVoice: nova']);

    // Не сохранилось — отмечен прежний.
    setNarrator.mockRejectedValueOnce(new Error('offline'));
    await choose(container, 'alloy');
    expect(chosen(container)).toEqual(['config.chooseVoice: nova']);
  });

  it('открывается на голосах того, что озвучивает сейчас', async () => {
    offered.mockResolvedValue({ ...OPENAI, chosen: 'nova' });
    const container = await open(connections('nova'));
    expect(source(container).value).toBe('2');
    expect(offered.mock.calls).toEqual([[2]]);
    expect(container.textContent).toContain('openaiconfig.narrator nova');
  });

  it('голос подключения, которого среди кнопок нет, можно вписать по имени — послушать и выбрать', async () => {
    const container = await open();
    expect(labelled(container, 'config.otherVoice'), 'локальные названы все').toBeNull();
    await act(async () => type(source(container), '2'));
    type(labelled(container, 'config.otherVoice'), ' masha ');
    await listen(container, 'masha');
    expect(preview).toHaveBeenLastCalledWith(2, 'masha', 'config.previewSample');
    await choose(container, 'masha');
    expect(setNarrator).toHaveBeenLastCalledWith(2, 'masha');
    expect(names(container)).toEqual(['alloy', 'nova', 'masha']);
    expect(chosen(container)).toEqual(['config.chooseVoice: masha']);
  });

  it('новая проба обрывает прежнюю', async () => {
    const container = await open();
    let late = (_: Blob) => {};
    preview.mockReturnValueOnce(new Promise((resolve) => (late = resolve)));
    await listen(container, 'Ксения');
    expect(container.textContent).toContain('chat.voicing');
    await listen(container, 'Айдар');
    expect(sounding()).toContain('blob:aidar');
    await act(async () => late(new Blob(['mp3'], { type: 'xenia' })));
    expect(sounding(), 'опоздавшая не звучит').toContain('blob:aidar');
    expect(labelled(container, 'chat.stopVoice: Айдар')).not.toBeNull();
    // Ушли к голосам другого сервиса — проба смолкла.
    await act(async () => type(source(container), '2'));
    expect(sounding()).toBeNull();
  });

  it('если проба не удалась, видна причина', async () => {
    const container = await open();
    const alert = () => container.querySelector('[role="alert"]')?.textContent;
    preview.mockRejectedValueOnce({ response: { data: new Blob(['сервис озвучки отказал']) } });
    await listen(container, 'Ксения');
    expect(alert()).toBe('chat.voiceFailed: сервис озвучки отказал');
    expect(labelled(container, 'chat.playVoice: Ксения'), 'можно повторить').not.toBeNull();
    await listen(container, 'Ксения');
    expect(alert()).toBeUndefined();
    expect(sounding()).toContain('blob:xenia');

    offered.mockRejectedValueOnce({ response: { data: 'запустите make speech-up' } });
    await act(async () => type(source(container), '2'));
    expect(alert()).toBe('config.voicesFailed: запустите make speech-up');
  });

  it('участник голосов и проб не видит', async () => {
    const container = await open(connections('nova'), false);
    expect(names(container)).toEqual([]);
    expect(container.querySelector('textarea')).toBeNull();
    expect(offered).not.toHaveBeenCalled();
    expect(container.querySelectorAll('select')[2]).toMatchObject({ value: '2', disabled: true });
  });
});
