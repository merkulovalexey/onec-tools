#!/bin/sh
# Копия базы PostgreSQL для backup в v8tool.yml:
#   backup: { command: "BACKUP_DIR=/backup PGDATABASE=app_test ./postgres.sh" }
# Адрес и пользователь — в PGHOST и PGUSER, пароль — в ~/.pgpass.
set -eu
: "${BACKUP_DIR:?}" "${PGDATABASE:?}"
file="$BACKUP_DIR/$PGDATABASE-$(date +%Y%m%d-%H%M%S).dump"
pg_dump --format=custom --file="$file.part"
# Незаконченная копия не должна выглядеть готовой.
pg_restore --list "$file.part" > /dev/null
mv "$file.part" "$file"
echo "Копия: $file"
