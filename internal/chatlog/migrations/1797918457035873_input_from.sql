ALTER TABLE input ADD COLUMN origin TEXT NOT NULL DEFAULT '';
ALTER TABLE input ADD COLUMN prompt TEXT NOT NULL DEFAULT '';
UPDATE input SET origin = '{"kind":"attn","name":"attn"}' WHERE author_id = 'attn' AND compact = '';
UPDATE entry SET kind = 'attn', data = json_object(
    'input', json_extract(data, '$.input'),
    'from', json('{"kind":"attn","name":"attn"}'),
    'text', json_extract(data, '$.text'),
    'at', json_extract(data, '$.at'))
  WHERE kind = 'user' AND json_extract(data, '$.author.id') = 'attn';
