import { forwardRef, type CSSProperties, type TextareaHTMLAttributes } from 'react';
import { Textarea } from './textarea';

// Точки вместо символов, как у `<input type="password">`, но с переносами
// строк: однострочное поле вырезает их и портит SSH-ключи и PEM.
const HIDDEN = { WebkitTextSecurity: 'disc' } as CSSProperties;

export const SecretTextarea = forwardRef<
  HTMLTextAreaElement,
  TextareaHTMLAttributes<HTMLTextAreaElement>
>(function SecretTextarea({ style, ...props }, ref) {
  return (
    <Textarea
      ref={ref}
      autoComplete="off"
      autoCapitalize="off"
      spellCheck={false}
      style={{ ...HIDDEN, ...style }}
      {...props}
    />
  );
});
