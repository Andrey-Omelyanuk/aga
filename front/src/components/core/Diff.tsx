import { diffLines, type Change } from 'diff';
import { cn } from '@/lib/utils';

const BOX = 'overflow-x-auto rounded-md border border-border bg-muted/40 text-xs leading-relaxed';
const ADDED = 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400';
const REMOVED = 'bg-red-500/10 text-destructive dark:text-red-400';

function lines(change: Change): string[] {
  const parts = change.value.split('\n');
  if (parts.at(-1) === '') parts.pop();
  return parts;
}

/** Строчный дифф двух текстов: только добавленные (+) и удалённые (-) строки,
 * без неизменного контекста («только diff»). Пусто, когда тексты равны. */
export const Diff = ({ oldText, newText }: { oldText: string; newText: string }) => {
  const changes = diffLines(oldText, newText).filter((c) => c.added || c.removed);
  if (changes.length === 0) return null;

  return (
    <pre className={cn('mt-2', BOX)}>
      {changes.map((change, i) =>
        lines(change).map((line, j) => (
          <div
            key={`${i}-${j}`}
            className={cn('whitespace-pre px-3', change.added ? ADDED : REMOVED)}
          >
            <span className="mr-2 inline-block w-4 select-none text-muted-foreground">
              {change.added ? '+' : '-'}
            </span>
            {line || ' '}
          </div>
        )),
      )}
    </pre>
  );
};

/** Первый подходящий префикс решает вид строки: заголовки файлов раньше +/-. */
const LINE_STYLES: Array<[RegExp, string]> = [
  [/^(diff --git |index |--- |\+\+\+ |new file mode|deleted file mode|Binary files)/, 'text-muted-foreground'],
  [/^@@/, 'bg-muted font-semibold text-muted-foreground'],
  [/^\+/, ADDED],
  [/^-/, REMOVED],
];

/** Готовый unified-дифф git построчно. */
export const UnifiedDiff = ({ diff }: { diff: string }) => (
  <pre className={BOX}>
    {diff.split('\n').map((line, i) => {
      const style = LINE_STYLES.find(([prefix]) => prefix.test(line))?.[1] ?? 'text-foreground';
      return (
        <div key={i} className={cn('whitespace-pre px-3', style)}>
          {line || ' '}
        </div>
      );
    })}
  </pre>
);
