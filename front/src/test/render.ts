import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';

/** Общее для тестов компонентов: отрисовка, ввод, клики. */

const mounted = new Map<HTMLElement, Root>();

function mount() {
  const container = document.createElement('div');
  document.body.appendChild(container);
  mounted.set(container, createRoot(container));
  return container;
}

/** Отрисовать; размонтируется само после теста (см. `setup.ts`). */
export function render(node: ReactNode) {
  const container = mount();
  act(() => mounted.get(container)!.render(node));
  return { container, unmount: () => unmount(container) };
}

/** То же, но дождаться ответов, которые компонент запросил при отрисовке. */
export async function renderLoaded(node: ReactNode) {
  const container = mount();
  await act(async () => mounted.get(container)!.render(node));
  return { container, unmount: () => unmount(container) };
}

function unmount(container: HTMLElement) {
  act(() => mounted.get(container)?.unmount());
  mounted.delete(container);
  container.remove();
}

export const unmountAll = () => [...mounted.keys()].forEach(unmount);

/** Ввести текст или выбрать пункт списка — так, чтобы это заметил React. */
export function type(el: Element, value: string) {
  const event = el instanceof HTMLSelectElement ? 'change' : 'input';
  act(() => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value')!.set!.call(el, value);
    el.dispatchEvent(new Event(event, { bubbles: true }));
  });
}

/** Нажать и дождаться последствий. */
export const click = (el: Element) => act(async () => (el as HTMLElement).click());

/** Кнопка с точно такой надписью; последняя — та, что в открытом диалоге. */
export const button = (within: ParentNode, label: string) =>
  [...within.querySelectorAll('button')].filter((b) => b.textContent?.trim() === label).at(-1);

/** Нажать кнопку с такой надписью. */
export const press = (within: ParentNode, label: string) => click(button(within, label)!);

/** Блок «Технические детали»; нет — `null`. */
export const techDetails = (within: ParentNode) =>
  within.querySelector<HTMLDetailsElement>('[data-testid="tech-details"]');

/** Раскрыть «Технические детали», как это делает человек. */
export const openTechDetails = (within: ParentNode) =>
  click(techDetails(within)!.querySelector('summary')!);

/** Поле по подписи (`aria-label`). */
export const field = <T extends HTMLElement = HTMLInputElement>(within: ParentNode, label: string) =>
  within.querySelector<T>(`[aria-label="${label}"]`)!;
