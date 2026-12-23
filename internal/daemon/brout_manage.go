package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"strings"

	"github.com/victorarias/attn/internal/bus"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/brout/gateway"
)

// A macOS keychain item takes a `security -i` line of at most 4,095 bytes (go-keyring's maxSecurityLineLen). The line
// spends 106 bytes on the command, the service and go-keyring's base64 prefix, and 48 on the item's name
// (<34-byte daemon id>/brout.secrets), which leaves 3,988 bytes of base64: 2,991 bytes of value.
const broutSecretsLimit = 2991

const broutTypeSafeRoute = "typesafe/jev-latest"

type broutHomeStore struct{ d *Daemon }

type broutProviderSecrets struct {
	APIKey  string            `json:"api_key,omitempty"`
	Headers map[string]string `json:"headers,omitempty"`
}

type broutSecrets map[string]broutProviderSecrets

func (s broutHomeStore) Load() (gateway.Config, error) {
	d := s.d
	if !d.home.Active() {
		return gateway.Config{}, nil
	}
	doc, err := parseBroutDocument(d.store.GetSetting(setting.BroutConfig.Key))
	if err != nil {
		return gateway.Config{}, err
	}
	var stored string
	d.home.broutLoad.mu.Lock()
	preloaded := d.home.broutLoad.preloaded
	d.home.broutLoad.mu.Unlock()
	if preloaded != nil {
		stored, err = preloaded.value, preloaded.err
	} else {
		stored, err = d.store.Secret(setting.BroutSecrets.Key)
	}
	if err != nil {
		return gateway.Config{}, err
	}
	var secrets broutSecrets
	if stored != "" && json.Unmarshal([]byte(stored), &secrets) != nil {
		return gateway.Config{}, fmt.Errorf("%s does not hold brout's secrets as JSON", setting.BroutSecrets.Key)
	}
	return secrets.fill(doc), nil
}

func (s broutHomeStore) Save(doc gateway.Config) error {
	_, err := s.saveReturningSecrets(doc)
	return err
}

func (s broutHomeStore) saveReturningSecrets(doc gateway.Config) (string, error) {
	d := s.d
	if refusal := d.home.Refusal("brout's document is kept at the home"); refusal != "" {
		return "", errors.New(refusal)
	}
	kept, secrets := splitBroutSecrets(doc)
	value := ""
	if len(secrets) > 0 {
		encoded, err := json.Marshal(secrets)
		if err != nil {
			return "", err
		}
		value = string(encoded)
	}
	if len(value) > broutSecretsLimit {
		return "", fmt.Errorf("brout's secrets take %d bytes, past the %d bytes one macOS keychain item holds; attn keeps every key and header value in one item, so shorten or remove one", len(value), broutSecretsLimit)
	}
	if _, err := d.store.SetSecret(setting.BroutSecrets.Key, value); err != nil {
		return "", err
	}
	text, err := json.Marshal(kept)
	if err != nil {
		return "", err
	}
	return value, d.store.SetSettingChecked(setting.BroutConfig.Key, string(text))
}

func parseBroutDocument(text string) (gateway.Config, error) {
	var doc gateway.Config
	if strings.TrimSpace(text) == "" {
		return doc, nil
	}
	if err := json.Unmarshal([]byte(text), &doc); err != nil {
		return gateway.Config{}, err
	}
	return doc, nil
}

func (secrets broutSecrets) fill(doc gateway.Config) gateway.Config {
	for name, p := range doc.Providers {
		held := secrets[name]
		if p.APIKey == gateway.Kept && held.APIKey != "" {
			p.APIKey = gateway.Set(held.APIKey)
		}
		p.Headers = maps.Clone(p.Headers)
		for header, value := range p.Headers {
			if value == gateway.Kept && held.Headers[header] != "" {
				p.Headers[header] = gateway.Set(held.Headers[header])
			}
		}
		doc.Providers[name] = p
	}
	return doc
}

func splitBroutSecrets(doc gateway.Config) (gateway.Config, broutSecrets) {
	var values struct {
		Providers map[string]broutProviderSecrets `json:"providers"`
	}
	encoded, _ := json.Marshal(doc)
	_ = json.Unmarshal(encoded, &values)
	secrets := broutSecrets{}
	kept := doc
	kept.Providers = make(map[string]gateway.Provider, len(doc.Providers))
	for name, p := range doc.Providers {
		held := values.Providers[name]
		maps.DeleteFunc(held.Headers, func(_, value string) bool { return value == "" })
		if held.APIKey != "" || len(held.Headers) > 0 {
			secrets[name] = held
		}
		if !p.APIKey.IsZero() {
			p.APIKey = gateway.Kept
		}
		p.Headers = maps.Clone(p.Headers)
		for header, value := range p.Headers {
			if !value.IsZero() {
				p.Headers[header] = gateway.Kept
			}
		}
		kept.Providers[name] = p
	}
	if len(doc.Providers) == 0 {
		kept.Providers = nil
	}
	return kept, secrets
}

func (d *Daemon) convertTypeSafeKeyWith(fetched broutKeychainFetch) (*string, error) {
	key := setting.BroutTypeSafeKey.Key
	if !d.home.Active() || d.store.GetSetting(key) == "" {
		return nil, nil
	}
	var savedSecrets *string
	if strings.TrimSpace(d.store.GetSetting(setting.BroutConfig.Key)) == "" {
		var value string
		var err error
		if fetched.hasLegacy {
			value, err = fetched.legacyValue, fetched.legacyErr
		} else {
			value, err = d.store.Secret(key)
		}
		if err != nil {
			return nil, err
		}
		if value != "" {
			typesafe := gateway.Provider{APIKey: gateway.Set(value), BaseURL: config.TypeSafeURL()}
			doc := gateway.Config{Routing: []string{broutTypeSafeRoute}, Providers: map[string]gateway.Provider{"typesafe": typesafe}}
			encoded, err := (broutHomeStore{d}).saveReturningSecrets(doc)
			if err != nil {
				return nil, err
			}
			savedSecrets = &encoded
		}
	}
	if _, err := d.store.SetSecret(key, ""); err != nil {
		return savedSecrets, err
	}
	d.store.DeleteSetting(key)
	d.logf("brout: converted %s into %s", key, setting.BroutConfig.Key)
	d.publishFacts([]bus.Event{
		{Name: FactSettingChanged, Subject: key},
		{Name: FactSettingChanged, Subject: setting.BroutSecrets.Key},
		{Name: FactSettingChanged, Subject: setting.BroutConfig.Key},
	})
	return savedSecrets, nil
}

type broutApplied struct {
	Document *protocol.BroutDocument `json:"document,omitempty"`
	Field    string                  `json:"field,omitempty"`
	Refusal  string                  `json:"refusal,omitempty"`
}

func (d *Daemon) broutApply(_ context.Context, msg protocol.BroutApplyMessage) (broutApplied, error) {
	if refusal := d.home.Refusal("brout's document is kept at the home"); refusal != "" {
		return broutApplied{}, errors.New(refusal)
	}
	doc, ignored, err := parseBroutApply(msg)
	if err == nil {
		d.home.broutLoad.reloadMu.Lock()
		err = d.home.brout.Apply(doc)
		if err == nil {
			d.cancelBroutLoad(nil)
		}
		d.home.broutLoad.reloadMu.Unlock()
	}
	if refused, ok := errors.AsType[*gateway.FieldError](err); ok {
		return broutApplied{Field: refused.Field, Refusal: refused.Message}, nil
	}
	if err != nil {
		return broutApplied{}, err
	}
	d.settingChanged(setting.BroutSecrets.Key, d.store.GetSetting(setting.BroutSecrets.Key))
	d.settingChanged(setting.BroutConfig.Key, d.store.GetSetting(setting.BroutConfig.Key))
	return broutApplied{Document: d.broutDocument(ignored)}, nil
}

func parseBroutApply(msg protocol.BroutApplyMessage) (gateway.Config, []string, error) {
	if strings.TrimSpace(msg.Document) == "" {
		return gateway.Config{}, nil, errors.New("the document is empty; to remove every provider and routing entry, apply a file that says routing = []")
	}
	switch msg.Format {
	case protocol.BroutFormatToml:
		return gateway.ParseTOML([]byte(msg.Document))
	case protocol.BroutFormatJson:
		var doc gateway.Config
		decoder := json.NewDecoder(strings.NewReader(msg.Document))
		decoder.DisallowUnknownFields()
		if err := decoder.Decode(&doc); err != nil {
			return gateway.Config{}, nil, fmt.Errorf("the document is not brout's JSON: %w", err)
		}
		return doc, nil, nil
	}
	return gateway.Config{}, nil, fmt.Errorf("format %q is not json or toml", msg.Format)
}

func (d *Daemon) broutDocument(ignored []string) *protocol.BroutDocument {
	doc := d.home.brout.Config()
	text, _ := json.Marshal(doc)
	return &protocol.BroutDocument{Document: string(text), Toml: string(doc.TOML()), Ignored: ignored}
}

func (d *Daemon) broutTest(ctx context.Context, msg protocol.BroutTestMessage) (*protocol.BroutTestResult, error) {
	if reason := d.broutUnavailableReason(); reason != "" {
		d.retryFailedBroutLoad()
		return nil, errors.New(reason)
	}
	attempt := d.home.brout.Test(ctx, msg.Model)
	result := &protocol.BroutTestResult{Model: msg.Model, Status: attempt.Status, DurationMs: int(attempt.Duration.Milliseconds())}
	if attempt.Error != "" {
		result.Error = protocol.Ptr(attempt.Error)
	}
	return result, nil
}

func (d *Daemon) registerBroutCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdBroutApply, besideClient, servedInRecovery, d.handleBroutWS).quiet()
	onApp(commands, protocol.CmdBroutTest, besideClient, servedInRecovery, d.handleBroutWS).quiet()
}

func (d *Daemon) handleBroutWS(client *wsClient, msg any) {
	response := protocol.BroutResultMessage{Event: protocol.EventBroutResult}
	var err error
	switch m := msg.(type) {
	case *protocol.BroutApplyMessage:
		response.RequestID = protocol.Deref(m.RequestID)
		var applied broutApplied
		applied, err = Call[broutApplied](d.life.Context(), d.router(), *m)
		response.Apply = applied.Document
		if applied.Refusal != "" {
			err = errors.New(applied.Refusal)
			response.Field = protocol.Ptr(applied.Field)
		}
	case *protocol.BroutTestMessage:
		response.RequestID = protocol.Deref(m.RequestID)
		response.Test, err = Call[*protocol.BroutTestResult](d.life.Context(), d.router(), *m)
	}
	response.Success = err == nil
	if err != nil {
		response.Error = protocol.Ptr(err.Error())
	}
	d.sendToClient(client, response)
}

func (d *Daemon) broutCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"brout show": command.Typed(func(_ context.Context, _ command.Caller, _ command.BroutShowArgs) (any, error) {
			if reason := d.broutUnavailableReason(); reason != "" {
				d.retryFailedBroutLoad()
				return nil, errors.New(reason)
			}
			return d.broutDocument(nil), nil
		}),
		"brout apply": command.Typed(func(ctx context.Context, _ command.Caller, args command.BroutApplyArgs) (any, error) {
			applied, err := d.broutApply(ctx, protocol.BroutApplyMessage{Cmd: protocol.CmdBroutApply, Document: args.Document, Format: protocol.BroutFormatToml})
			if err != nil {
				return nil, err
			}
			if applied.Refusal != "" {
				return nil, &command.Refusal{Code: "invalid_config", Message: applied.Refusal, Fix: "Fix " + applied.Field + " and apply the file again."}
			}
			return applied.Document, nil
		}),
		"brout test": command.Typed(func(ctx context.Context, _ command.Caller, args command.BroutTestArgs) (any, error) {
			if reason := d.broutUnavailableReason(); reason != "" {
				d.retryFailedBroutLoad()
				return nil, errors.New(reason)
			}
			models := d.home.brout.Routing()
			if model := args.Model; model != "" {
				models = []string{model}
			}
			results := protocol.BroutTestResults{Results: []protocol.BroutTestResult{}}
			for _, model := range models {
				tested, err := d.broutTest(ctx, protocol.BroutTestMessage{Cmd: protocol.CmdBroutTest, Model: model})
				if err != nil {
					return nil, err
				}
				results.Results = append(results.Results, *tested)
			}
			return results, nil
		}),
	}
}
