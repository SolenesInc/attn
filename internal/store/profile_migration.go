package store

import (
	"database/sql"

	"github.com/victorarias/attn/internal/profilemigration"
	"github.com/victorarias/attn/internal/profiles"
)

type ProfileMigrationView struct {
	State    profiles.MigrationState
	Manifest profilemigration.Manifest
	Plan     profilemigration.Plan
	Live     []profilemigration.GroupState
}

func (v ProfileMigrationView) PlacementRequired() bool {
	return v.State.Phase == profilemigration.PhasePlacementRequired
}

func loadProfileMigration(tx *sql.Tx) (ProfileMigrationView, error) {
	var view ProfileMigrationView
	state := &view.State
	found, err := rowFound(tx.QueryRow(`SELECT schema_version, phase, revision, imported_groups, draft FROM profile_migration WHERE id = 1`),
		&state.SchemaVersion, &state.Phase, &state.Revision, &state.ImportedGroups, &state.Draft)
	if err != nil {
		return view, err
	}
	if !found {
		return view, profiles.Errorf(profiles.CodeNotFound, "no workspace conversion is recorded in this database")
	}
	if view.Manifest, err = profilemigration.DecodeManifest(state.ImportedGroups); err != nil {
		return view, err
	}
	if !view.PlacementRequired() {
		return view, nil
	}
	if view.Plan, err = profilemigration.DecodePlan(state.Draft); err != nil {
		return view, err
	}
	desktops, err := listDesktops(tx, view.Manifest.ProfileID)
	if err != nil {
		return view, err
	}
	view.Live = profilemigration.LiveGroups(view.Manifest, desktops)
	view.Plan = view.Plan.Reconcile(desktops).Retire(view.Live)
	return view, nil
}
