import type { Meta, StoryObj } from '@storybook/react';
import { LlmList } from './LlmList';
import { llmApi, type Llm } from '@/models/project';

// Ядра у Storybook нет: голоса — отсюда, а проба честно говорит, что не вышла.
llmApi.narratorVoices = async (id) => ({
  voices:
    id === null
      ? [
          { id: 'xenia', name: 'Ксения', group: 'Silero', noncommercial: true },
          { id: 'aidar', name: 'Айдар', group: 'Silero', noncommercial: true },
          { id: 'F1', name: 'Женский 1', group: 'Supertonic', noncommercial: false },
          { id: 'M1', name: 'Мужской 1', group: 'Supertonic', noncommercial: false },
        ]
      : ['alloy', 'coral', 'nova'].map((name) => ({ id: name, name, group: null, noncommercial: false })),
  chosen: id === null ? null : 'alloy',
});
llmApi.previewVoice = async () => {
  throw new Error('no core');
};

const connections: Llm[] = [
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
  {
    id: 3,
    name: 'openai-voice',
    api_url: 'https://api.openai.com/v1',
    has_api_key: true,
    api_key_hint: 'sk-proj-9f3c…a1b2',
    model_name: 'gpt-4o-mini-tts',
    is_default: false,
    narrator_voice: 'alloy',
    native_tools: true,
  },
] as Llm[];

const meta = {
  title: 'project/LlmList',
  component: LlmList,
  args: {
    connections,
    onChanged: () => {},
    canEdit: true,
  },
} satisfies Meta<typeof LlmList>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Connections: Story = {};

/** Участник (не админ): только просмотр, без формы и кнопок правки. */
export const ReadOnly: Story = { args: { canEdit: false } };