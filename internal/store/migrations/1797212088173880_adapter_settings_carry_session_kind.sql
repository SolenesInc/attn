UPDATE OR IGNORE settings SET key = CASE
  WHEN key GLOB '*_executable' THEN substr(key, 1, length(key) - length('_executable')) || '_terminal_executable'
  WHEN key GLOB 'default_model_*' THEN 'default_terminal_model_' || substr(key, length('default_model_') + 1)
  WHEN key GLOB 'default_effort_*' THEN 'default_terminal_effort_' || substr(key, length('default_effort_') + 1)
  ELSE 'default_terminal_context_window_cap_' || substr(key, length('default_context_window_cap_') + 1)
END
WHERE ((key GLOB '*_executable' AND key NOT GLOB '*_terminal_executable' AND key NOT GLOB '*_chat_executable' AND key NOT IN ('editor_executable'))
  OR key GLOB 'default_model_*' OR key GLOB 'default_effort_*' OR key GLOB 'default_context_window_cap_*');
DELETE FROM settings WHERE ((key GLOB '*_executable' AND key NOT GLOB '*_terminal_executable' AND key NOT GLOB '*_chat_executable' AND key NOT IN ('editor_executable'))
  OR key GLOB 'default_model_*' OR key GLOB 'default_effort_*' OR key GLOB 'default_context_window_cap_*');
