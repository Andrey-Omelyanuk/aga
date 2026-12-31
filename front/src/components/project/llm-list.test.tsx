import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { keyPatch } from './connection';
import { LlmList } from './LlmList';
import { llmApi, type Llm } from '@/models/project';
import { render, type } from '@/test/render';

function renderList(connections: Llm[], canEdit = true) {
  return render(<LlmList connections={connections} onChanged={() => {}} canEdit={canEdit} />);
}

describe('LlmList', () => {
  it('shows created connections: name, url API, key presence (not the key) and model', () => {
    const connections = [
      {
        id: 1,
        name: 'ollama-local',
        api_url: 'http://llm:11434/v1',
        has_api_key: true,
        model_name: 'qwen3:0.6b',
        is_default: true,
        native_tools: true,
      },
      {
        id: 2,
        name: 'vllm-cluster',
        api_url: 'http://vllm:8000/v1',
        has_api_key: false,
        model_name: 'qwen2.5:7b',
        is_default: false,
        native_tools: false,
      },
    ] as Llm[];

    const { container } = renderList(connections);
    const text = container.textContent ?? '';

    expect(text).toContain('ollama-local');
    expect(text).toContain('http://llm:11434/v1');
    // Ключ write-only: виден только признак «задан».
    expect(text).toContain('config.key config.keySet');
    expect(text).toContain('qwen3:0.6b');
    expect(text).toContain('config.default');
    expect(text).toContain('vllm-cluster');
    expect(text).toContain('http://vllm:8000/v1');
    expect(text).toContain('qwen2.5:7b');
    // Режим инструментов: нативный tool calling или запасной текстовый.
    expect(text).toContain('config.tools');
    expect(text).toContain('config.toolCalling');
    expect(text).toContain('config.textMode');
  });

  it('default LLM form offers connections and an empty choice', () => {
    const connections = [
      {
        id: 1,
        name: 'ollama-local',
        api_url: 'http://llm:11434/v1',
        has_api_key: false,
        model_name: 'qwen3:0.6b',
        is_default: true,
        native_tools: true,
      },
    ] as Llm[];

    const { container } = renderList(connections);
    const select = container.querySelector('select');
    expect(select).not.toBeNull();
    expect((select as HTMLSelectElement).value).toBe('1');
    const options = Array.from(select?.querySelectorAll('option') ?? []).map(
      (o) => o.textContent,
    );
    expect(options).toContain('ollama-local');
    expect(options).toContain('config.none');
  });

  it('admin chooses and clears the connection that transcribes voice', async () => {
    const setSpeech = vi.spyOn(llmApi, 'setSpeech').mockResolvedValue({} as never);
    const connections = [
      { id: 1, name: 'ollama-local', is_default: true, is_speech: false },
      { id: 2, name: 'whisper', is_default: false, is_speech: true },
    ] as Llm[];
    const { container } = renderList(connections);
    const speech = container.querySelectorAll('select')[1];
    expect(speech.value).toBe('2');
    // Без подключения голос расшифровывает локальный Whisper, а не никто.
    expect(speech.options[0].textContent).toBe('config.speechLocal');
    expect(container.textContent).toContain('whisperconfig.speech');

    await act(async () => type(speech, '1'));
    await act(async () => type(speech, ''));
    expect(setSpeech.mock.calls).toEqual([[1], [null]]);
    setSpeech.mockRestore();
  });

  it('admin chooses the connection and the voice that read answers aloud, and clears them', async () => {
    const setNarrator = vi.spyOn(llmApi, 'setNarrator').mockResolvedValue({} as never);
    const connections = [
      { id: 1, name: 'ollama-local', narrator_voice: null },
      { id: 2, name: 'openai', narrator_voice: 'alloy' },
    ] as Llm[];
    const { container } = renderList(connections);
    const choice = container.querySelectorAll('select')[2];
    const form = choice.closest('form')!;
    const voice = () => form.querySelector('input')!;
    expect([choice.value, voice().value]).toEqual(['2', 'alloy']);
    // Без подключения читает локальный голос, а не никто.
    expect(choice.options[0].textContent).toBe('config.narratorLocal');
    expect(container.textContent).toContain('openaiconfig.narrator alloy');
    expect(form.querySelector('button'), 'менять нечего').toBeNull();

    const save = () => act(async () => form.querySelector('button')!.click());
    type(choice, '1');
    type(voice(), ' ');
    expect(form.querySelector('button')!.disabled, 'без голоса не сохранить').toBe(true);
    type(voice(), ' nova ');
    await save();
    type(choice, '');
    expect(form.querySelector('input')).toBeNull();
    await save();
    expect(setNarrator.mock.calls).toEqual([[1, 'nova'], [null, '']]);
    setNarrator.mockRestore();
  });

  it('participant sees connections read-only: no form, edit or delete', () => {
    const connections = [
      {
        id: 1,
        name: 'ollama-local',
        api_url: 'http://llm:11434/v1',
        has_api_key: true,
        model_name: 'qwen3:0.6b',
        is_default: true,
        native_tools: true,
      },
    ] as Llm[];
    const { container } = renderList(connections, false);
    const text = container.textContent ?? '';
    expect(text).toContain('ollama-local');
    expect(text).toContain('config.adminOnly');
    const buttons = Array.from(container.querySelectorAll('button')).map((b) => b.textContent);
    expect(buttons).not.toContain('config.edit');
    expect(buttons).not.toContain('config.delete');
    expect(buttons).not.toContain('config.createConnection');
    expect((container.querySelector('select') as HTMLSelectElement).disabled).toBe(true);
  });

  it('entering only the key keeps the other connection settings', async () => {
    const update = vi.spyOn(llmApi, 'update').mockResolvedValue({} as never);
    const connections = [
      {
        id: 2,
        name: 'opencode-go',
        api_url: 'https://opencode.ai/inference/go/openai/v1',
        has_api_key: false,
        model_name: 'deepseek-v4.1-flash',
        is_default: true,
        native_tools: true,
        max_tokens: 16384,
        temperature: null,
      },
    ] as Llm[];
    const { container } = renderList(connections);
    const button = (text: string) =>
      Array.from(container.querySelectorAll('button')).find((b) => b.textContent === text)!;

    act(() => button('config.edit').click());
    // Первое поле пароля — форма создания, второе — правка подключения.
    const key = container.querySelectorAll<HTMLInputElement>('input[type=password]')[1];
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(key, 'go-key');
      key.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => button('config.save').click());

    expect(update).toHaveBeenCalledWith(2, {
      name: 'opencode-go',
      api_url: 'https://opencode.ai/inference/go/openai/v1',
      api_key: 'go-key',
      model_name: 'deepseek-v4.1-flash',
      native_tools: true,
      max_tokens: 16384,
      temperature: null,
    });
    update.mockRestore();
  });

  it('edit payload keeps, replaces or clears the hidden key', () => {
    expect(keyPatch({ api_key: '', clear_key: false })).toEqual({});
    expect(keyPatch({ api_key: '  ', clear_key: false })).toEqual({});
    expect(keyPatch({ api_key: ' new ', clear_key: false })).toEqual({ api_key: 'new' });
    expect(keyPatch({ api_key: 'new', clear_key: true })).toEqual({ api_key: '' });
  });
});
