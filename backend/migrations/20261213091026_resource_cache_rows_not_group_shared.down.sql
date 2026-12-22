DROP POLICY IF EXISTS see_member ON resource;
CREATE POLICY see_member ON resource FOR ALL TO windmill_user
USING (
    SPLIT_PART(resource.path, '/', 1) = 'g'
    AND SPLIT_PART(resource.path, '/', 2) = ANY((SELECT regexp_split_to_array(current_setting('session.groups'), ','))::text[])
);
