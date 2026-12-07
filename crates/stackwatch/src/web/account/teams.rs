//! Shared team workflows backed by ownership-checking database functions.

use axum::extract::{Path, RawQuery, State};
use serde::Deserialize;
use sqlx::FromRow;

use super::*;

const TEAMS: &str = "/teams";

pub(super) fn routes(routes: Routes<AccountState>) -> Routes<AccountState> {
    routes
        .route(Access::SignedIn, TEAMS, form_limit(get(list).post(create)))
        .route(Access::SignedIn, "/teams/{id}", get(detail))
        .route(
            Access::SignedIn,
            "/teams/{id}/invite",
            form_limit(post(invite)),
        )
        .route(
            Access::SignedIn,
            "/teams/{id}/revoke",
            form_limit(post(revoke)),
        )
        .route(
            Access::Public,
            "/team-invite",
            form_limit(get(invite_page).post(accept)),
        )
        .route(
            Access::SignedIn,
            "/teams/{id}/role",
            form_limit(post(set_role)),
        )
        .route(
            Access::SignedIn,
            "/teams/{id}/leave",
            form_limit(get(leave_page).post(leave)),
        )
        .route(
            Access::SignedIn,
            "/teams/{id}/delete",
            form_limit(get(delete_page).post(delete)),
        )
        .route(
            Access::SignedIn,
            "/teams/{id}/move",
            form_limit(post(move_stack)),
        )
}

#[derive(Debug, FromRow)]
struct Team {
    id: Uuid,
    name: String,
    kind: String,
    role: String,
}

impl Team {
    fn personal(&self) -> bool {
        self.kind == "personal"
    }
    fn owner(&self) -> bool {
        self.role == "owner"
    }
}

#[derive(FromRow)]
struct TeamMember {
    user_id: Uuid,
    role: String,
    own: bool,
}

#[derive(FromRow)]
struct TeamStack {
    id: Uuid,
    name: String,
}

#[derive(Template)]
#[template(path = "teams-list.html")]
struct ListPage {
    layout: Layout,
    csrf: String,
    teams: Vec<Team>,
}

async fn team(tx: &mut WebTransaction, user: UserId, id: Uuid) -> Result<Team, AppError> {
    query_as(
        "SELECT team.id, team.name, team.kind, member.role FROM app.team AS team
            JOIN app.team_member AS member ON member.team_id = team.id
            WHERE team.id = $1 AND member.user_id = $2",
    )
    .bind(id)
    .bind(user.0)
    .fetch_optional(tx.connection())
    .await
    .map_err(db_error)?
    .ok_or(AppError::NotFound)
}

fn team_id(id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(id).map_err(|_| AppError::NotFound)
}

fn detail_redirect(id: Uuid) -> Response {
    Redirect::to(&format!("{TEAMS}/{id}")).into_response()
}

async fn list(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let teams = query_as(
        "SELECT team.id, team.name, team.kind, member.role FROM app.team AS team
        JOIN app.team_member AS member ON member.team_id = team.id WHERE member.user_id = $1
        ORDER BY team.kind, lower(team.name), team.id",
    )
    .bind(user.0)
    .fetch_all(tx.connection())
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(page(&ListPage {
        layout: Layout::signed_in("Teams", TEAMS),
        csrf: csrf(&session).await?,
        teams,
    }))
}

#[derive(Deserialize)]
struct NewTeam {
    name: String,
}

async fn create(
    State(state): State<AccountState>,
    principal: Principal,
    ProtectedForm(form): ProtectedForm<NewTeam>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let name = form.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Ok(problem(
            StatusCode::BAD_REQUEST,
            "Check the team name",
            "Enter a name from 1 to 80 characters.",
        ));
    }
    let mut tx = tenant(&state.database, user).await?;
    let id: Option<Uuid> = query_scalar("SELECT app.create_shared_team($1)")
        .bind(name)
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(match id {
        Some(id) => detail_redirect(id),
        None => problem(
            StatusCode::CONFLICT,
            "Team could not be created",
            "Check your shared team limit.",
        ),
    })
}

#[derive(Template)]
#[template(path = "teams-detail.html")]
struct DetailPage {
    layout: Layout,
    csrf: String,
    team: Team,
    members: Vec<TeamMember>,
    stacks: Vec<TeamStack>,
    movable: Vec<TeamStack>,
}

async fn detail(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
    Path(team_path): Path<String>,
) -> Result<Response, AppError> {
    let id = team_id(&team_path)?;
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let team = team(&mut tx, user, id).await?;
    let members = query_as(
        "SELECT user_id, role, user_id = $2 AS own FROM app.team_member
                            WHERE team_id = $1 ORDER BY own DESC, role, user_id",
    )
    .bind(id)
    .bind(user.0)
    .fetch_all(tx.connection())
    .await
    .map_err(db_error)?;
    let stacks =
        query_as("SELECT id, name FROM app.stack WHERE team_id = $1 ORDER BY lower(name), id")
            .bind(id)
            .fetch_all(tx.connection())
            .await
            .map_err(db_error)?;
    let movable = if team.owner() {
        query_as(
            "SELECT stack.id, stack.name FROM app.stack AS stack
             JOIN app.team_member AS member ON member.team_id = stack.team_id
             WHERE stack.team_id <> $1 AND member.user_id = $2 AND member.role = 'owner'
             ORDER BY lower(stack.name), stack.id",
        )
        .bind(id)
        .bind(user.0)
        .fetch_all(tx.connection())
        .await
        .map_err(db_error)?
    } else {
        Vec::new()
    };
    tx.commit().await.map_err(db_error)?;
    Ok(page(&DetailPage {
        layout: Layout::signed_in("Team", TEAMS),
        csrf: csrf(&session).await?,
        team,
        members,
        stacks,
        movable,
    }))
}

#[derive(Deserialize)]
struct NewInvite {
    role: String,
}

#[derive(Template)]
#[template(path = "teams-invite-created.html")]
struct InvitePage {
    layout: Layout,
    invitation: String,
    team_id: Uuid,
}

async fn invite(
    State(state): State<AccountState>,
    principal: Principal,
    Path(path): Path<String>,
    ProtectedForm(form): ProtectedForm<NewInvite>,
) -> Result<Response, AppError> {
    let id = team_id(&path)?;
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let team = team(&mut tx, user, id).await?;
    if !team.owner() || team.personal() {
        return Err(AppError::Forbidden);
    }
    let token = Id::default().to_string();
    let created: bool = query_scalar("SELECT app.create_invite($1, $2, $3)")
        .bind(id)
        .bind(&form.role)
        .bind(token_digest(&token).as_slice())
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    if !created {
        return Ok(problem(
            StatusCode::CONFLICT,
            "Invitation could not be created",
            "Check the role and revoke unused links to free an invitation slot.",
        ));
    }
    Ok(private(page(&InvitePage {
        layout: Layout::signed_in("Invitation link", TEAMS),
        invitation: state.base.join(&format!("/team-invite?token={token}")),
        team_id: id,
    })))
}

async fn invite_page(
    principal: Principal,
    session: Session,
    RawQuery(query): RawQuery,
) -> Result<Response, AppError> {
    let token = query_token(query.as_deref()).ok_or(AppError::NotFound)?;
    link_page(
        principal,
        session,
        token,
        "Join a StackWatch team",
        "Confirm the invitation to join the shared team.",
        "/team-invite",
        "Accept invitation",
    )
    .await
}

async fn accept(
    State(state): State<AccountState>,
    principal: Principal,
    ProtectedForm(form): ProtectedForm<LinkToken>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    if !valid_link_token(&form.token) {
        return Err(AppError::NotFound);
    }
    let mut tx = tenant(&state.database, user).await?;
    let id: Option<Uuid> = query_scalar("SELECT app.accept_invite($1)")
        .bind(token_digest(&form.token).as_slice())
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(match id {
        Some(id) => detail_redirect(id),
        None => problem(
            StatusCode::CONFLICT,
            "Invitation unavailable",
            "Ask a team owner for a fresh invitation if you still need access.",
        ),
    })
}

async fn revoke(
    State(state): State<AccountState>,
    principal: Principal,
    Path(path): Path<String>,
    ProtectedForm(_): ProtectedForm<EmptyForm>,
) -> Result<Response, AppError> {
    let id = team_id(&path)?;
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let team = team(&mut tx, user, id).await?;
    if !team.owner() || team.personal() {
        return Err(AppError::Forbidden);
    }
    let revoked: bool = query_scalar("SELECT app.revoke_team_invites($1)")
        .bind(id)
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    if !revoked {
        return Err(AppError::Forbidden);
    }
    Ok(detail_redirect(id))
}

#[derive(Deserialize)]
struct RoleForm {
    member: String,
    role: String,
}

async fn set_role(
    State(state): State<AccountState>,
    principal: Principal,
    Path(path): Path<String>,
    ProtectedForm(form): ProtectedForm<RoleForm>,
) -> Result<Response, AppError> {
    let id = team_id(&path)?;
    let member = team_id(&form.member)?;
    let user = current_user(principal)?;
    let role = (form.role != "remove").then_some(form.role.as_str());
    let mut tx = tenant(&state.database, user).await?;
    let team = team(&mut tx, user, id).await?;
    if !team.owner() || team.personal() {
        return Err(AppError::Forbidden);
    }
    let updated = write_role(&mut tx, id, member, role).await?;
    tx.commit().await.map_err(db_error)?;
    if !updated {
        return Ok(problem(
            StatusCode::CONFLICT,
            "Role could not be changed",
            "A shared team must retain at least one owner.",
        ));
    }
    Ok(if user.0 == member && role.is_none() {
        Redirect::to(TEAMS).into_response()
    } else {
        detail_redirect(id)
    })
}

async fn write_role(
    tx: &mut WebTransaction,
    id: Uuid,
    member: Uuid,
    role: Option<&str>,
) -> Result<bool, AppError> {
    query_scalar("SELECT app.set_team_role($1, $2, $3)")
        .bind(id)
        .bind(member)
        .bind(role)
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)
}

#[derive(Template)]
#[template(path = "teams-confirm.html")]
struct ConfirmPage {
    layout: Layout,
    csrf: String,
    team_id: Uuid,
    team_name: String,
    deleting: bool,
}

async fn confirm_page(
    state: AccountState,
    principal: Principal,
    session: Session,
    id: Uuid,
    deleting: bool,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let team = team(&mut tx, user, id).await?;
    if team.personal() || deleting && !team.owner() {
        return Err(AppError::Forbidden);
    }
    tx.commit().await.map_err(db_error)?;
    let title = if deleting {
        "Delete team"
    } else {
        "Leave team"
    };
    Ok(page(&ConfirmPage {
        layout: Layout::signed_in(title, TEAMS),
        csrf: csrf(&session).await?,
        team_id: id,
        team_name: team.name,
        deleting,
    }))
}

async fn leave_page(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
    Path(path): Path<String>,
) -> Result<Response, AppError> {
    confirm_page(state, principal, session, team_id(&path)?, false).await
}

async fn delete_page(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
    Path(path): Path<String>,
) -> Result<Response, AppError> {
    confirm_page(state, principal, session, team_id(&path)?, true).await
}

async fn leave(
    State(state): State<AccountState>,
    principal: Principal,
    Path(path): Path<String>,
    ProtectedForm(_): ProtectedForm<EmptyForm>,
) -> Result<Response, AppError> {
    let id = team_id(&path)?;
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    if team(&mut tx, user, id).await?.personal() {
        return Err(AppError::Forbidden);
    }
    let left = write_role(&mut tx, id, user.0, None).await?;
    tx.commit().await.map_err(db_error)?;
    if !left {
        return Ok(problem(
            StatusCode::CONFLICT,
            "Transfer team ownership",
            "A shared team must retain at least one owner.",
        ));
    }
    Ok(Redirect::to(TEAMS).into_response())
}

async fn delete(
    State(state): State<AccountState>,
    principal: Principal,
    Path(path): Path<String>,
    ProtectedForm(_): ProtectedForm<EmptyForm>,
) -> Result<Response, AppError> {
    let id = team_id(&path)?;
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let team = team(&mut tx, user, id).await?;
    if !team.owner() || team.personal() {
        return Err(AppError::Forbidden);
    }
    let removed: bool = query_scalar("SELECT app.delete_shared_team($1)")
        .bind(id)
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    if !removed {
        return Err(AppError::Forbidden);
    }
    Ok(Redirect::to(TEAMS).into_response())
}

#[derive(Deserialize)]
struct MoveStack {
    stack: String,
}

async fn move_stack(
    State(state): State<AccountState>,
    principal: Principal,
    Path(path): Path<String>,
    ProtectedForm(form): ProtectedForm<MoveStack>,
) -> Result<Response, AppError> {
    let destination = team_id(&path)?;
    let stack = team_id(&form.stack)?;
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let source = query_scalar::<_, Uuid>("SELECT team_id FROM app.stack WHERE id = $1")
        .bind(stack)
        .fetch_optional(tx.connection())
        .await
        .map_err(db_error)?
        .ok_or(AppError::NotFound)?;
    if !team(&mut tx, user, source).await?.owner()
        || !team(&mut tx, user, destination).await?.owner()
    {
        return Err(AppError::Forbidden);
    }
    let moved: bool = query_scalar("SELECT app.move_stack($1, $2)")
        .bind(stack)
        .bind(destination)
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    if !moved {
        return Ok(problem(
            StatusCode::CONFLICT,
            "Stack could not be moved",
            "Verify your alert address and check the destination’s stack names and inventory limit.",
        ));
    }
    Ok(detail_redirect(destination))
}
