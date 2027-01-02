-- Бан после неверных паролей подряд (`chat/users.rs`): сколько их уже было и
-- закрыт ли вход. Верный пароль, смена пароля и снятие бана обнуляют оба.
ALTER TABLE chat_users ADD COLUMN failed_logins INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_users ADD COLUMN banned INTEGER NOT NULL DEFAULT 0;
