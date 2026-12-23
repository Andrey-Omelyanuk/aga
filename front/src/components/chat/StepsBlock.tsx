import { useTranslation } from 'react-i18next';
import { cn } from '@/lib/utils';
import type { ChatMessage } from '@/models/chat';

export interface StepsBlockProps {
  steps: ChatMessage[];
  /** Работа ещё идёт: в свёрнутом блоке видна последняя команда. */
  live?: boolean;
  /** Имя автора — для тестов и вспомогательных технологий. */
  author: string;
}

/** Стрелка раскрытия: у `summary` с flex своего маркера нет. */
const Chevron = ({ className }: { className: string }) => (
  <span aria-hidden="true" className={cn('shrink-0 text-[9px] text-muted-foreground transition-transform', className)}>
    ▶
  </span>
);

const firstLine = (text: string) => text.trim().split('\n')[0];

/** Подряд идущие шаги агента одним свёрнутым блоком: сколько команд и за
 *  сколько времени; внутри — каждая команда с выводом. */
export function StepsBlock({ steps, live = false, author }: StepsBlockProps) {
  const { t } = useTranslation();
  const last = steps[steps.length - 1];
  const minutes = Math.round(
    (Date.parse(last.created_at) - Date.parse(steps[0].created_at)) / 60_000,
  );
  return (
    <details
      data-testid="steps"
      data-author={author}
      className="group/steps my-1.5 overflow-hidden rounded-lg border border-border"
    >
      <summary className="flex cursor-pointer items-baseline gap-2 px-3 py-1.5 text-[13px] text-muted-foreground hover:bg-muted/50">
        <Chevron className="group-open/steps:rotate-90" />
        <span className="shrink-0">
          <span className="font-medium text-foreground">
            {t('chat.steps', { count: steps.length })}
          </span>
          {minutes > 0 && <> {t('chat.stepsMinutes', { count: minutes })}</>}
        </span>
        {live && (
          <code className="min-w-0 truncate text-xs group-open/steps:hidden">
            {firstLine(last.body)}
          </code>
        )}
      </summary>
      {steps.map((step) => (
        <details
          key={step.id}
          id={`msg-${step.id}`}
          data-testid="step"
          data-message-id={step.id}
          data-author={author}
          className="group/step border-t border-border"
        >
          <summary className="flex cursor-pointer items-baseline gap-2 px-3 py-1.5 hover:bg-muted/50">
            <Chevron className="group-open/step:rotate-90" />
            <code className="min-w-0 truncate text-xs">{firstLine(step.body)}</code>
          </summary>
          <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-words border-t border-border bg-muted/50 px-3 py-2 text-xs">
            {step.body.trim().includes('\n') && (
              <span className="mb-2 block border-b border-border pb-2">{step.body}</span>
            )}
            {step.hidden || t('chat.stepNoOutput')}
          </pre>
        </details>
      ))}
    </details>
  );
}
