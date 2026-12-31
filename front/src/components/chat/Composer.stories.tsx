import type { Meta, StoryObj } from '@storybook/react';
import { Composer } from './Composer';
import { reviewer, storyMessages, storyPeople } from './fixtures.stories-data';

const meta = {
  title: 'chat/Composer',
  component: Composer,
  args: {
    chatId: 1,
    placeholder: 'Введите сообщение...',
    participants: storyPeople,
    invitable: [reviewer],
    shortcuts: [{ id: 1, name: 'review', content: 'Проверь дифф и прогони тесты, замечания — списком.' }],
    onSent: () => {},
    hint: true,
  },
  decorators: [
    (Story) => (
      <div className="pt-56">
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof Composer>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Наберите `@` или `/` — подсказка откроется над полем. */
export const Default: Story = {};

/** В команде есть дежурный: видно, кто ответит без `@имени`, и можно включить «Общение». */
export const Duty: Story = { args: { chatId: 3, duty: 'duty' } };

/** Ответ на сообщение — в том числе на вопрос агента. */
export const Reply: Story = {
  args: { chatId: 2, replyTo: { author: 'coder', message: storyMessages[storyMessages.length - 1] } },
};
