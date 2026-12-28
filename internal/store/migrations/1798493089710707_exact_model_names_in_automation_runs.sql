WITH names(moving, exact) AS (VALUES
    ('"model":"opus"', '"model":"claude-opus-5-6"'),
    ('"model":"opus[1m]"', '"model":"claude-opus-5-6[1m]"'),
    ('"model":"fable"', '"model":"claude-fable-5-2"'),
    ('"model":"fable[1m]"', '"model":"claude-fable-5-2[1m]"'),
    ('"model":"sonnet"', '"model":"claude-sonnet-5-6"'),
    ('"model":"sonnet[1m]"', '"model":"claude-sonnet-5-6[1m]"'),
    ('"model":"haiku"', '"model":"claude-haiku-5-5"'),
    ('"model":"haiku[1m]"', '"model":"claude-haiku-5-5[1m]"'),
    ('"model":"default"', '"model":""')
)
UPDATE automation_runs SET snapshot_json = replace(snapshot_json, names.moving, names.exact)
FROM names
WHERE instr(snapshot_json, '"driver":"claude"')
    AND instr(snapshot_json, names.moving)
    AND NOT EXISTS (
        SELECT 1 FROM automation_definitions
        WHERE automation_definitions.id = automation_runs.definition_id
            AND instr(automation_definitions.spec_json, names.moving)
    );

WITH names(moving, exact) AS (VALUES
    ('"advisor":"opus"', '"advisor":"claude-opus-5-6"'),
    ('"advisor":"opus[1m]"', '"advisor":"claude-opus-5-6[1m]"'),
    ('"advisor":"fable"', '"advisor":"claude-fable-5-2"'),
    ('"advisor":"fable[1m]"', '"advisor":"claude-fable-5-2[1m]"'),
    ('"advisor":"sonnet"', '"advisor":"claude-sonnet-5-6"'),
    ('"advisor":"sonnet[1m]"', '"advisor":"claude-sonnet-5-6[1m]"'),
    ('"advisor":"haiku"', '"advisor":"claude-haiku-5-5"'),
    ('"advisor":"haiku[1m]"', '"advisor":"claude-haiku-5-5[1m]"'),
    ('"advisor":"default"', '"advisor":""')
)
UPDATE automation_runs SET snapshot_json = replace(snapshot_json, names.moving, names.exact)
FROM names
WHERE instr(snapshot_json, '"driver":"claude"')
    AND instr(snapshot_json, names.moving)
    AND NOT EXISTS (
        SELECT 1 FROM automation_definitions
        WHERE automation_definitions.id = automation_runs.definition_id
            AND instr(automation_definitions.spec_json, names.moving)
    );
