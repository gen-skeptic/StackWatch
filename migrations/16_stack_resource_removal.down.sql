REVOKE DELETE ON app.site FROM sw_web;
DROP POLICY site_web_delete ON app.site;
DROP FUNCTION app.remove_stack_item(uuid, uuid);
